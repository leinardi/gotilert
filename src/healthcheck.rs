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

//! `--healthcheck`: probes the `/healthz` of a gotilert serving on `server.listen_address` and
//! returns the exit code, 0 only for a 200. The image is distroless: there is no shell or curl a
//! `HEALTHCHECK` could run instead.
//!
//! The address is read with the same loader as the server's, from the same `--config` and
//! environment, but only `server.listen_address` matters: any other problem of the configuration
//! is the server's to report. A host-less or unspecified address is probed on the loopback of its
//! family.
//!
//! The client is hyper-util's legacy client on its `HttpConnector`: no proxy variable, no
//! redirect (a 3xx is the answer, and not a 200), no kept connection. One 3 s deadline covers the
//! connect, the request and the body.

use std::error::Error as _;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use bytes::Bytes;
use http::{Request, StatusCode};
use http_body_util::{BodyExt as _, Empty};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use tokio::time::Instant;

use crate::config::{self, ListenAddress};
use crate::server::HEALTHZ_PATH;

/// The deadline of a whole probe.
pub const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// How much of an unhealthy answer's body is read for its reason.
pub const HEALTHCHECK_REASON_LIMIT: usize = 4096;

/// The key the probe reads.
const LISTEN_ADDRESS_KEY: &str = "server.listen_address";

/// The section that holds it.
const SERVER_KEY: &str = "server";

/// The `/healthz` URL of a gotilert listening on `address`.
#[must_use]
pub fn healthz_url(address: ListenAddress) -> String {
    let host = match address.host {
        None => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(IpAddr::V4(host)) if host.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(IpAddr::V6(host)) if host.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        Some(host) => host,
    };
    format!(
        "http://{}{HEALTHZ_PATH}",
        SocketAddr::new(host, address.port)
    )
}

/// Reads `server.listen_address` from the configuration at `path` (`explicit` when given with
/// `--config`) and `environment`, probes it, and returns the exit code, after writing why to
/// `out` when it is not 0.
pub async fn run_healthcheck(
    path: &Path,
    explicit: bool,
    environment: &[(String, String)],
    out: &mut impl Write,
) -> i32 {
    let draft = match config::load_from(path, explicit, environment) {
        Ok(draft) => draft,
        Err(error) => {
            let _ = writeln!(out, "healthcheck: {error}");
            return 1;
        }
    };
    // A `server` that did not decode (null, or not a mapping) leaves no address, and probing the
    // default one could reach another gateway. An unknown key under `server` leaves the address
    // it set, or the default one when it set none.
    if let Some(problem) = draft.problems.iter().find(|problem| {
        problem.key == LISTEN_ADDRESS_KEY
            || (problem.key == SERVER_KEY && !problem.rule.starts_with(crate::config::UNKNOWN_KEY))
    }) {
        let _ = writeln!(
            out,
            "healthcheck: {LISTEN_ADDRESS_KEY} ({}): {}",
            problem.source, problem.rule
        );
        return 1;
    }
    probe(&healthz_url(draft.listen_address.unwrap_or_default()), out).await
}

/// The error and every cause under it: hyper-util's `Display` shows one level only.
fn error_chain(error: &hyper_util::client::legacy::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Gets `url` and returns 0 for a 200; 1 otherwise, after writing
/// `healthcheck: <url>: <status>[: <reason>]` (the reason being the first line of at most 4096
/// bytes of the body, trimmed) or `healthcheck: Get "<url>": <error>` to `out`.
pub async fn probe(url: &str, out: &mut impl Write) -> i32 {
    let deadline = Instant::now() + HEALTHCHECK_TIMEOUT;
    let mut connector = HttpConnector::new();
    connector.enforce_http(true);
    let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new())
        .pool_max_idle_per_host(0)
        .build(connector);
    let request = match Request::get(url).body(Empty::new()) {
        Ok(request) => request,
        Err(error) => {
            let _ = writeln!(out, "healthcheck: parse \"{url}\": {error}");
            return 1;
        }
    };
    let response = match tokio::time::timeout_at(deadline, client.request(request)).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => {
            let _ = writeln!(out, "healthcheck: Get \"{url}\": {}", error_chain(&error));
            return 1;
        }
        Err(_) => {
            let _ = writeln!(
                out,
                "healthcheck: Get \"{url}\": no answer within {}s",
                HEALTHCHECK_TIMEOUT.as_secs()
            );
            return 1;
        }
    };
    if response.status() == StatusCode::OK {
        return 0;
    }
    let status = response.status().to_string().into_bytes();
    // What could be read before an error or the deadline is still used.
    let mut body = response.into_body();
    let mut read = Vec::new();
    while read.len() < HEALTHCHECK_REASON_LIMIT {
        let Ok(Some(Ok(frame))) = tokio::time::timeout_at(deadline, body.frame()).await else {
            break;
        };
        if let Some(data) = frame.data_ref() {
            let room = HEALTHCHECK_REASON_LIMIT - read.len();
            read.extend_from_slice(&data[..data.len().min(room)]);
        }
    }
    let first_line = read.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let reason = first_line.trim_ascii();
    let mut line = format!("healthcheck: {url}: ").into_bytes();
    line.extend_from_slice(&status);
    if !reason.is_empty() {
        line.extend_from_slice(b": ");
        line.extend_from_slice(reason);
    }
    line.push(b'\n');
    let _ = out.write_all(&line);
    1
}

#[cfg(test)]
mod tests;
