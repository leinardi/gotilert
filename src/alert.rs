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

//! A message as an Alertmanager alert: the labels, the annotations and the firing window.
//!
//! Labels: `defaults.labels`, then the app's `labels` over them, then the computed `alertname`,
//! `app`, `severity`, `priority` and `gotilert_id` over both. `gotilert_id` makes every message
//! its own alert: Alertmanager deduplicates by labels, so without it two messages with the same
//! labels would merge into one notification.

use std::collections::BTreeMap;
use std::time::Duration;

use jiff::Timestamp;
use serde::Serialize;

use crate::config::{App, Defaults};
use crate::gotify::{self, Message};

/// The longest summary cut from a message, in characters, before the ellipsis.
const SUMMARY_CHARS: usize = 120;

/// One alert in the body of `POST /api/v2/alerts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    /// The labels, which identify the alert.
    pub labels: BTreeMap<String, String>,
    /// The annotations: `summary`, `description` and the mapped extras.
    pub annotations: BTreeMap<String, String>,
    /// When the message arrived.
    #[serde(with = "rfc3339")]
    pub starts_at: Timestamp,
    /// `starts_at` plus `defaults.ttl`.
    #[serde(with = "rfc3339")]
    pub ends_at: Timestamp,
}

mod rfc3339 {
    use jiff::Timestamp;
    use serde::Serializer;

    /// RFC 3339 in UTC, as jiff's `Display` writes it (`2026-01-02T03:04:05.123Z`).
    pub(super) fn serialize<S: Serializer>(
        time: &Timestamp,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(time)
    }
}

/// The alert for `message`, posted as `app` and numbered `id`, at `now`.
#[must_use]
pub fn build(defaults: &Defaults, app: &App, message: &Message, id: u64, now: Timestamp) -> Alert {
    let severities = app
        .severity_from_priority
        .as_ref()
        .unwrap_or(&defaults.severity_from_priority);
    let alertname = app.alertname.as_deref().unwrap_or(&defaults.alertname);

    let mut labels = defaults.labels.clone();
    labels.extend(
        app.labels
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    for (name, value) in [
        ("alertname", alertname.to_owned()),
        ("app", app.name.clone()),
        (
            "severity",
            severities.severity(message.priority).to_string(),
        ),
        ("priority", message.priority.to_string()),
        ("gotilert_id", id.to_string()),
    ] {
        labels.insert(name.to_owned(), value);
    }

    let mut annotations = gotify::annotations(&message.extras);
    annotations.insert("summary".to_owned(), summary(&app.name, message));
    annotations.insert("description".to_owned(), message.message.clone());

    Alert {
        labels,
        annotations,
        starts_at: now,
        ends_at: end(now, defaults.ttl),
    }
}

/// The title, else the message cut at [`SUMMARY_CHARS`] characters with `…`, else the app name.
fn summary(app: &str, message: &Message) -> String {
    let title = message.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    let text = message.message.trim();
    if text.is_empty() {
        return app.to_owned();
    }
    match text.char_indices().nth(SUMMARY_CHARS) {
        None => text.to_owned(),
        Some((cut, _)) => format!("{}…", &text[..cut]),
    }
}

/// `now + ttl`, saturating at the largest timestamp.
fn end(now: Timestamp, ttl: Duration) -> Timestamp {
    jiff::SignedDuration::try_from(ttl)
        .ok()
        .and_then(|ttl| now.checked_add(ttl).ok())
        .unwrap_or(Timestamp::MAX)
}

#[cfg(test)]
mod tests;
