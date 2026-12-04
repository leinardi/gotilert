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

//! The metric families: the inventory golden, the bounded labels and the counters.

use std::time::Duration;

use http::{Method, StatusCode};
use service_kit::BuildInfo;

use super::{Metrics, method_label};

const BUILD: BuildInfo = BuildInfo {
    version: "v2.0.0",
    commit: "abc123",
    date: "2026-01-02T03:04:05Z",
};

/// The families gotilert exports: each `# HELP` and `# TYPE` line, and each sample's name with
/// its label names, values dropped.
fn inventory(exposition: &str) -> String {
    inventory_of(exposition, "gotilert_")
}

/// [`inventory`] of the families whose names start with `prefix`.
fn inventory_of(exposition: &str, prefix: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in exposition.lines() {
        let entry = if let Some(comment) = line.strip_prefix("# ") {
            let family = comment.split(' ').nth(1).unwrap_or_default();
            if !family.starts_with(prefix) {
                continue;
            }
            line.to_owned()
        } else if line.starts_with(prefix) {
            sample_shape(line)
        } else {
            continue;
        };
        if lines.last() != Some(&entry) {
            lines.push(entry);
        }
    }
    lines.join("\n") + "\n"
}

/// `name{a,b}` of the sample `name{a="1",b="2"} 3`.
fn sample_shape(line: &str) -> String {
    let Some((name, rest)) = line.split_once('{') else {
        return line.split(' ').next().unwrap_or_default().to_owned();
    };
    let mut names = Vec::new();
    let mut rest = rest;
    while let Some((label, after)) = rest.split_once("=\"") {
        names.push(label.trim_start_matches(','));
        // Skip the value: up to the next quote not escaped.
        let mut escaped = false;
        let end = after
            .char_indices()
            .find(|&(_, character)| {
                let closes = character == '"' && !escaped;
                escaped = character == '\\' && !escaped;
                closes
            })
            .map_or(after.len(), |(index, _)| index + 1);
        rest = &after[end..];
    }
    format!("{name}{{{}}}", names.join(","))
}

/// Every family appears once something was counted; the golden is the contract dashboards key on.
#[test]
fn the_inventory_matches_the_golden() {
    let metrics = Metrics::new(BUILD);
    metrics.observe_request(
        &Method::POST,
        "/message",
        StatusCode::OK,
        Duration::from_millis(3),
    );
    metrics.forwarded("app");
    metrics.upstream_failure("app");
    let actual = inventory(&metrics.render());
    let golden = include_str!("../../tests/testdata/metrics/inventory.txt");
    assert_eq!(
        actual, golden,
        "the metric inventory changed; if on purpose, update tests/testdata/metrics/inventory.txt and \
         the README:\n{actual}"
    );
}

/// The buckets are the Prometheus Go client's `DefBuckets`, which dashboards' quantiles assume.
#[test]
fn the_duration_buckets_are_go_s_defaults() {
    let metrics = Metrics::new(BUILD);
    metrics.observe_request(&Method::GET, "/healthz", StatusCode::OK, Duration::ZERO);
    let exposition = metrics.render();
    let bounds: Vec<&str> = exposition
        .lines()
        .filter(|line| line.starts_with("gotilert_http_request_duration_seconds_bucket"))
        .filter_map(|line| line.split("le=\"").nth(1)?.split('"').next())
        .collect();
    assert_eq!(
        bounds,
        [
            "0.005", "0.01", "0.025", "0.05", "0.1", "0.25", "0.5", "1.0", "2.5", "5.0", "10.0",
            "+Inf"
        ]
    );
}

#[test]
fn build_info_carries_the_stamps() {
    let exposition = Metrics::new(BUILD).render();
    assert!(
        exposition.contains(
            "gotilert_build_info{version=\"v2.0.0\",commit=\"abc123\",date=\"2026-01-02T03:04:05Z\"} 1"
        ),
        "{exposition}"
    );
}

/// The `process_*` families (Linux only: the collector reads `/proc`), pinned as the
/// `gotilert_*` ones are: names, types and label names, values dropped.
#[cfg(target_os = "linux")]
#[test]
fn the_process_inventory_matches_the_golden() {
    let actual = inventory_of(&Metrics::new(BUILD).render(), "process_");
    let golden = include_str!("../../tests/testdata/metrics/process-inventory.txt");
    assert_eq!(
        actual, golden,
        "the process metric inventory changed; if on purpose, update \
         tests/testdata/metrics/process-inventory.txt:\n{actual}"
    );
}

#[test]
fn only_standard_methods_are_labels() {
    assert_eq!(method_label(&Method::GET), "GET");
    assert_eq!(method_label(&Method::TRACE), "TRACE");
    let brew = Method::from_bytes(b"BREW").expect("a method token");
    assert_eq!(method_label(&brew), "OTHER");
    let lower = Method::from_bytes(b"get").expect("a method token");
    assert_eq!(method_label(&lower), "OTHER");
}

#[test]
fn forwards_and_failures_count_per_app() {
    let metrics = Metrics::new(BUILD);
    metrics.forwarded("alpha");
    metrics.forwarded("alpha");
    metrics.upstream_failure("beta");
    let exposition = metrics.render();
    assert!(
        exposition.contains("gotilert_forwarded_alerts_total{app=\"alpha\"} 2"),
        "{exposition}"
    );
    assert!(
        exposition.contains("gotilert_upstream_failures_total{app=\"beta\"} 1"),
        "{exposition}"
    );
}
