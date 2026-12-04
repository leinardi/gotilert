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

//! The gateway's metrics on prometheus-client, taken through service-kit's re-export:
//!
//! - `gotilert_http_requests_total{method,path,status}` and
//!   `gotilert_http_request_duration_seconds{method,path,status}` (the Prometheus Go client's
//!   default buckets), counted for every request;
//! - `gotilert_forwarded_alerts_total{app}` and `gotilert_upstream_failures_total{app}`, one
//!   per forward;
//! - `gotilert_build_info{version,commit,date}`, always 1;
//! - the `process_*` families of service-kit's `ProcessCollector`.
//!
//! Every label value comes from a bounded set: `method` is a standard method or `OTHER`,
//! `path` a route or `unmatched`, `app` a configured app name. Never a value a client chose.

use std::time::Duration;

use http::{Method, StatusCode};
use service_kit::BuildInfo;
use service_kit::process::ProcessCollector;
use service_kit::prometheus_client::metrics::counter::Counter;
use service_kit::prometheus_client::metrics::family::Family;
use service_kit::prometheus_client::metrics::gauge::Gauge;
use service_kit::prometheus_client::metrics::histogram::Histogram;
use service_kit::prometheus_client::registry::Registry;

/// The default histogram buckets, as the Prometheus Go client's `DefBuckets`.
pub const DEF_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

/// The `Content-Type` of [`Metrics::render`]'s body.
pub const CONTENT_TYPE: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

/// The `path` label of a request that matched no route.
pub const UNMATCHED: &str = "unmatched";

/// The `method` label of a request whose method is not a standard one.
pub const OTHER_METHOD: &str = "OTHER";

/// `method`, `path` and `status`, in that order.
type RequestLabels = [(&'static str, String); 3];

/// `app`.
type AppLabels = [(&'static str, String); 1];

/// The request histogram's constructor.
type HistogramFn = fn() -> Histogram;

/// The gateway's registry and the families it updates.
#[derive(Debug)]
pub struct Metrics {
    registry: Registry,
    requests: Family<RequestLabels, Counter>,
    durations: Family<RequestLabels, Histogram, HistogramFn>,
    forwarded: Family<AppLabels, Counter>,
    failures: Family<AppLabels, Counter>,
}

impl Metrics {
    /// The registry with every family, `gotilert_build_info` set from `build`, and the process
    /// collector.
    #[must_use]
    pub fn new(build: BuildInfo) -> Self {
        let mut registry = Registry::default();
        let requests = Family::<RequestLabels, Counter>::default();
        let durations: Family<RequestLabels, Histogram, HistogramFn> =
            Family::new_with_constructor(|| Histogram::new(DEF_BUCKETS));
        let forwarded = Family::<AppLabels, Counter>::default();
        let failures = Family::<AppLabels, Counter>::default();
        let build_info = Family::<[(&'static str, String); 3], Gauge>::default();
        build_info
            .get_or_create(&[
                ("version", build.version.to_owned()),
                ("commit", build.commit.to_owned()),
                ("date", build.date.to_owned()),
            ])
            .set(1);
        // prometheus-client appends `_total` to a counter's name and a period to every help text.
        registry.register(
            "gotilert_http_requests",
            "Total number of HTTP requests handled",
            requests.clone(),
        );
        registry.register(
            "gotilert_http_request_duration_seconds",
            "HTTP request duration in seconds",
            durations.clone(),
        );
        registry.register(
            "gotilert_forwarded_alerts",
            "Total number of alerts successfully forwarded to Alertmanager",
            forwarded.clone(),
        );
        registry.register(
            "gotilert_upstream_failures",
            "Total number of failures when calling upstream Alertmanager",
            failures.clone(),
        );
        registry.register(
            "gotilert_build_info",
            "The version, commit and build date of the running gotilert",
            build_info,
        );
        registry.register_collector(Box::new(ProcessCollector::new()));
        Self {
            registry,
            requests,
            durations,
            forwarded,
            failures,
        }
    }

    /// Counts a request answered with `status` after `elapsed`. `path` is the route it matched,
    /// or [`UNMATCHED`].
    pub fn observe_request(
        &self,
        method: &Method,
        path: &str,
        status: StatusCode,
        elapsed: Duration,
    ) {
        let labels = [
            ("method", method_label(method).to_owned()),
            ("path", path.to_owned()),
            ("status", status.as_u16().to_string()),
        ];
        self.requests.get_or_create(&labels).inc();
        self.durations
            .get_or_create(&labels)
            .observe(elapsed.as_secs_f64());
    }

    /// Counts an alert of `app` that Alertmanager accepted.
    pub fn forwarded(&self, app: &str) {
        self.forwarded
            .get_or_create(&[("app", app.to_owned())])
            .inc();
    }

    /// Counts a forward of `app` that failed.
    pub fn upstream_failure(&self, app: &str) {
        self.failures
            .get_or_create(&[("app", app.to_owned())])
            .inc();
    }

    /// The exposition, as OpenMetrics text.
    ///
    /// # Panics
    ///
    /// Never in practice: encoding into a `String` does not fail.
    #[must_use]
    pub fn render(&self) -> String {
        let mut body = String::new();
        service_kit::prometheus_client::encoding::text::encode(&mut body, &self.registry)
            .unwrap_or_else(|error| panic!("encode the exposition: {error}"));
        body
    }
}

/// The `method` label: a standard method as it is, anything else [`OTHER_METHOD`], since a
/// client can send any token as the method.
#[must_use]
pub fn method_label(method: &Method) -> &'static str {
    const STANDARD: [&str; 9] = [
        "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "CONNECT", "OPTIONS", "TRACE",
    ];
    STANDARD
        .into_iter()
        .find(|standard| *standard == method.as_str())
        .unwrap_or(OTHER_METHOD)
}

#[cfg(test)]
mod tests;
