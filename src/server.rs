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

//! The HTTP server: an axum router served by service-kit's HTTP/1 server (hyper) with a 5 s
//! header-read timeout, a 15 s write-stall timeout and a drain bounded by
//! `server.shutdown_timeout`.
//!
//! Routes: `POST /message` (Gotify's), `GET /healthz` (always `ok`), `GET /readyz`
//! (Alertmanager's `/-/ready`) and `GET /metrics`. Every error is answered in Gotify's shape
//! (`error.rs`), except the `503` of `/readyz`: a probe's answer, plain text with the reason, as
//! 1.x's. Every request is logged and counted under bounded labels; the log has the
//! method, the path without its query (where a token may be), the status and the duration.

mod error;
mod message;

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{get, post};
use clock::Clock;
use service_kit::http::{Lifecycle, Outcome, ServerConfig};
use tokio::net::{TcpListener, TcpSocket};
use tokio::time::Instant;
use tracing::info;

use crate::config::{App, ListenAddress};
use crate::forward::Forwarder;
use crate::metrics::{self, Metrics, UNMATCHED};
pub use error::GotifyError;

/// Gotify's endpoint.
pub const MESSAGE_PATH: &str = "/message";
/// The liveness endpoint, which the healthcheck requests.
pub const HEALTHZ_PATH: &str = "/healthz";
/// The readiness endpoint: Alertmanager's `/-/ready`.
pub const READYZ_PATH: &str = "/readyz";
/// The metrics endpoint.
pub const METRICS_PATH: &str = "/metrics";

/// How long a client may take to send a request's head, as 1.x's `ReadHeaderTimeout`.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a write may wait without a byte leaving before the connection is closed.
pub const WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(15);

/// How long an authenticated client may take to send a message's body.
pub const BODY_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest message body, as 1.x's: 1 MiB.
pub const MAX_BODY_BYTES: usize = 1 << 20;

/// The `Content-Type` of the probes' answers.
const TEXT_PLAIN: &str = "text/plain; charset=utf-8";

/// The backlog of the listening socket.
const BACKLOG: u32 = 1024;

/// One configured app and its Gotify id.
#[derive(Debug)]
struct Registered {
    app: App,
    /// The `appid` of the answers: FNV-1a (32-bit) of the name, as 1.x's.
    id: u32,
}

/// The apps, by token.
struct Apps(HashMap<String, Registered>);

impl Apps {
    fn new(apps: &[App]) -> Self {
        Self(
            apps.iter()
                .map(|app| {
                    let registered = Registered {
                        app: app.clone(),
                        id: app_id(&app.name),
                    };
                    (app.token.expose().to_owned(), registered)
                })
                .collect(),
        )
    }

    fn find(&self, token: &str) -> Option<&Registered> {
        self.0.get(token)
    }
}

impl fmt::Debug for Apps {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The keys are tokens: only the names are shown.
        formatter
            .debug_list()
            .entries(self.0.values().map(|registered| &registered.app.name))
            .finish()
    }
}

/// FNV-1a (32-bit) of `name`'s bytes.
fn app_id(name: &str) -> u32 {
    const OFFSET: u32 = 2_166_136_261;
    const PRIME: u32 = 16_777_619;
    name.bytes().fold(OFFSET, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(PRIME)
    })
}

/// What the handlers share.
pub struct Gateway {
    apps: Apps,
    forwarder: Forwarder,
    metrics: Arc<Metrics>,
    clock: Arc<dyn Clock>,
    /// The id of the last message accepted.
    last_id: AtomicU64,
    body_timeout: Duration,
}

impl Gateway {
    /// The gateway for `apps`, forwarding through `forwarder`, counting into `metrics` and
    /// dating its answers with `clock`.
    #[must_use]
    pub fn new(
        apps: &[App],
        forwarder: Forwarder,
        metrics: Arc<Metrics>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            apps: Apps::new(apps),
            forwarder,
            metrics,
            clock,
            last_id: AtomicU64::new(0),
            body_timeout: BODY_READ_TIMEOUT,
        }
    }

    /// The gateway with a shorter body timeout, for the tests.
    #[cfg(test)]
    fn with_body_timeout(mut self, timeout: Duration) -> Self {
        self.body_timeout = timeout;
        self
    }
}

impl fmt::Debug for Gateway {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Gateway")
            .field("apps", &self.apps)
            .field("forwarder", &self.forwarder)
            .field("body_timeout", &self.body_timeout)
            .finish_non_exhaustive()
    }
}

/// The gateway's routes; any other path is a Gotify-shaped 404, any other method on a route a
/// Gotify-shaped 405.
pub fn router(gateway: Arc<Gateway>) -> Router {
    Router::new()
        .route(
            MESSAGE_PATH,
            post(message::post).fallback(|| async { GotifyError::method_not_allowed("POST") }),
        )
        .route(HEALTHZ_PATH, probe(get(healthz)))
        .route(READYZ_PATH, probe(get(readyz)))
        .route(METRICS_PATH, probe(get(scrape)))
        .fallback(|| async { GotifyError::not_found() })
        .layer(middleware::from_fn_with_state(
            Arc::clone(&gateway),
            observe,
        ))
        .with_state(gateway)
}

/// A `GET` route, `HEAD` included, with Gotify's 405 for any other method.
fn probe(
    route: axum::routing::MethodRouter<Arc<Gateway>>,
) -> axum::routing::MethodRouter<Arc<Gateway>> {
    route.fallback(|| async { GotifyError::method_not_allowed("GET, HEAD") })
}

/// Logs and counts every request. The `path` label is the route the request matched, never the
/// path it sent.
async fn observe(State(gateway): State<Arc<Gateway>>, request: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let route = request.extensions().get::<MatchedPath>().map_or_else(
        || UNMATCHED.to_owned(),
        |matched| matched.as_str().to_owned(),
    );
    let response = next.run(request).await;
    let elapsed = start.elapsed();
    let status = response.status();
    info!(
        method = %method,
        path,
        status = status.as_u16(),
        duration = ?elapsed,
        "http request"
    );
    gateway
        .metrics
        .observe_request(&method, &route, status, elapsed);
    response
}

fn text(status: StatusCode, body: String) -> Response {
    (status, [(header::CONTENT_TYPE, TEXT_PLAIN)], body).into_response()
}

async fn healthz() -> Response {
    text(StatusCode::OK, "ok\n".to_owned())
}

/// `ok`, or why Alertmanager is not ready with a 503.
async fn readyz(State(gateway): State<Arc<Gateway>>) -> Response {
    match gateway.forwarder.ready().await {
        Ok(()) => text(StatusCode::OK, "ok\n".to_owned()),
        Err(error) => text(StatusCode::SERVICE_UNAVAILABLE, format!("{error}\n")),
    }
}

async fn scrape(State(gateway): State<Arc<Gateway>>) -> Response {
    (
        [(header::CONTENT_TYPE, metrics::CONTENT_TYPE)],
        gateway.metrics.render(),
    )
        .into_response()
}

/// `server.listen_address` could not be bound.
#[derive(Debug, thiserror::Error)]
#[error("cannot listen on {address}: {source}")]
pub struct ListenError {
    address: ListenAddress,
    source: io::Error,
}

/// Binds `address`, with `SO_REUSEADDR`. Without a host it listens on `[::]`, dual-stack
/// whatever `net.ipv6.bindv6only` says, or on `0.0.0.0` where the host has no IPv6.
///
/// # Errors
///
/// A [`ListenError`] naming the address and the system's reason.
pub fn bind(address: ListenAddress) -> Result<TcpListener, ListenError> {
    let fail = |source| ListenError { address, source };
    let Some(host) = address.host else {
        let any_v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), address.port);
        return match listen_on(any_v6) {
            Err(error) if error.raw_os_error() == Some(libc::EAFNOSUPPORT) => listen_on(
                SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), address.port),
            )
            .map_err(fail),
            bound => bound.map_err(fail),
        };
    };
    listen_on(SocketAddr::new(host, address.port)).map_err(fail)
}

fn listen_on(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = if address.is_ipv6() {
        TcpSocket::new_v6()?
    } else {
        TcpSocket::new_v4()?
    };
    socket.set_reuseaddr(true)?;
    if address.is_ipv6() && address.ip().is_unspecified() {
        // Dual-stack whatever net.ipv6.bindv6only says, so IPv4 clients reach `[::]` too.
        socket2::SockRef::from(&socket).set_only_v6(false)?;
    }
    socket.bind(address)?;
    socket.listen(BACKLOG)
}

/// Serves `router` on `listener` until `lifecycle` is stopped or accepting fails, then drains for
/// at most `drain`.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    lifecycle: &Lifecycle,
    drain: Duration,
) -> Outcome {
    let config = ServerConfig::new(HEADER_READ_TIMEOUT, WRITE_STALL_TIMEOUT, drain);
    service_kit::http::serve(listener, router, config, lifecycle).await
}

#[cfg(test)]
mod tests;
