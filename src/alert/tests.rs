/*
 * MIT License
 *
 * Copyright (c) 2026 Roberto Leinardi
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

//! The alert mapping, with the ported severity tests.

use std::collections::BTreeMap;
use std::time::Duration;

use jiff::Timestamp;

use super::build;
use crate::config::{App, Defaults, Secret, Severity, SeverityMap};
use crate::gotify::Message;

fn severities(entries: &[(u64, Severity)]) -> SeverityMap {
    SeverityMap::new(entries.iter().copied().collect()).expect("a non-empty list")
}

/// Go: `TestSeverityForPriorityExactMatch`
#[test]
fn severity_exact_match() {
    let map = severities(&[
        (0, Severity::Info),
        (2, Severity::Warning),
        (5, Severity::Critical),
    ]);
    assert_eq!(map.severity(2), Severity::Warning);
}

/// Go: `TestSeverityForPriorityClosestLower`
#[test]
fn severity_closest_lower() {
    let map = severities(&[
        (0, Severity::Info),
        (2, Severity::Warning),
        (5, Severity::Critical),
    ]);
    assert_eq!(map.severity(3), Severity::Warning);
    assert_eq!(map.severity(u64::MAX), Severity::Critical);
}

/// Go: `TestSeverityForPriorityBelowAllChoosesSmallestKey`
#[test]
fn severity_below_all_is_the_lowest_entry() {
    let map = severities(&[(5, Severity::Critical), (10, Severity::Warning)]);
    assert_eq!(map.severity(1), Severity::Critical);
}

fn defaults() -> Defaults {
    Defaults {
        alertname: "GotilertNotification".to_owned(),
        ttl: Duration::from_secs(300),
        labels: BTreeMap::from([
            ("source".to_owned(), "gotilert".to_owned()),
            ("team".to_owned(), "ops".to_owned()),
            ("severity".to_owned(), "planted".to_owned()),
        ]),
        severity_from_priority: severities(&[(0, Severity::Info), (5, Severity::Warning)]),
    }
}

fn app(alertname: Option<&str>, own: Option<SeverityMap>) -> App {
    App {
        name: "truenas".to_owned(),
        token: Secret::new("token"),
        alertname: alertname.map(str::to_owned),
        labels: BTreeMap::from([("team".to_owned(), "storage".to_owned())]),
        severity_from_priority: own,
    }
}

fn message(text: &str, title: &str, priority: u64) -> Message {
    Message {
        message: text.to_owned(),
        title: title.to_owned(),
        priority,
        extras: serde_json::Map::new(),
    }
}

#[test]
fn labels_merge_with_the_computed_ones_winning() {
    let now: Timestamp = "2026-01-02T03:04:05Z".parse().expect("a timestamp");
    let alert = build(
        &defaults(),
        &app(None, None),
        &message("disk full", "", 7),
        42,
        now,
    );
    assert_eq!(
        alert.labels,
        BTreeMap::from(
            [
                ("alertname", "GotilertNotification"),
                ("app", "truenas"),
                ("gotilert_id", "42"),
                ("priority", "7"),
                ("severity", "warning"),
                ("source", "gotilert"),
                ("team", "storage"),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
        )
    );
    assert_eq!(alert.annotations["summary"], "disk full");
    assert_eq!(alert.annotations["description"], "disk full");
    assert_eq!(alert.starts_at, now);
    assert_eq!(alert.ends_at.to_string(), "2026-01-02T03:09:05Z");
    let json = serde_json::to_value(&alert).expect("serialisable");
    assert_eq!(json["startsAt"], "2026-01-02T03:04:05Z");
    assert_eq!(json["endsAt"], "2026-01-02T03:09:05Z");
}

#[test]
fn an_app_list_and_alertname_replace_the_defaults() {
    let own = severities(&[(3, Severity::Critical)]);
    let alert = build(
        &defaults(),
        &app(Some("Disk"), Some(own)),
        &message("x", "Title", 1),
        1,
        Timestamp::UNIX_EPOCH,
    );
    assert_eq!(alert.labels["alertname"], "Disk");
    assert_eq!(alert.labels["severity"], "critical");
    assert_eq!(alert.annotations["summary"], "Title");
}

#[test]
fn a_long_message_is_cut_at_a_character() {
    let text = "é".repeat(130);
    let alert = build(
        &defaults(),
        &app(None, None),
        &message(&text, " ", 0),
        1,
        Timestamp::UNIX_EPOCH,
    );
    let summary = &alert.annotations["summary"];
    assert_eq!(summary.chars().count(), 121);
    assert!(summary.ends_with("é…"));
    assert_eq!(alert.annotations["description"], text);
}

#[test]
fn the_extras_become_annotations() {
    let mut message = message("x", "", 0);
    message.extras =
        serde_json::json!({"client::notification": {"click": {"url": "https://example.com"}}})
            .as_object()
            .expect("an object")
            .clone();
    let alert = build(
        &defaults(),
        &app(None, None),
        &message,
        1,
        Timestamp::UNIX_EPOCH,
    );
    assert_eq!(alert.annotations["gotify_click_url"], "https://example.com");
}
