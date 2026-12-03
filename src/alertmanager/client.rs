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

//! The client: one connection pool, the credentials, the two endpoints and the budgets.

use std::time::Duration;

use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE};
use http::{HeaderValue, Method, Request, StatusCode, Uri};
use http_body_util::Full;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};
use tokio::time::Instant;

use super::retry::{MAX_ATTEMPTS, backoff};
use super::{BuildError, ForwardError, tls};
use crate::alert::Alert;
use crate::config::{Alertmanager, Auth};

/// How long the readiness probe waits for `/-/ready`.
pub const READY_TIMEOUT: Duration = Duration::from_secs(2);

/// How long an idle pooled connection is kept.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// A client for one Alertmanager. Cheap to clone: the pool is shared.
#[derive(Clone)]
pub struct Client {
    http: HyperClient<HttpsConnector<HttpConnector>, Full<Bytes>>,
    alerts: Uri,
    ready: Uri,
    /// The `Authorization` value, marked sensitive.
    authorization: Option<HeaderValue>,
    timeout: Duration,
    attempt_timeout: Duration,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Client")
            .field("alerts", &self.alerts)
            .field("ready", &self.ready)
            .field(
                "authorization",
                &self.authorization.as_ref().map(|_| "<redacted>"),
            )
            .field("timeout", &self.timeout)
            .field("attempt_timeout", &self.attempt_timeout)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// The client for `settings`. It needs a tokio runtime to send, not to be built.
    ///
    /// # Errors
    ///
    /// A [`BuildError`] when the TLS settings cannot be used.
    pub fn new(settings: &Alertmanager) -> Result<Self, BuildError> {
        let tls = tls::client_config(&settings.tls, settings.url.is_https())?;
        Self::with_tls(settings, tls)
    }

    /// [`Client::new`] trusting `native` as the system's roots, for the tests.
    #[cfg(test)]
    pub(super) fn with_native_roots(
        settings: &Alertmanager,
        native: Vec<rustls::pki_types::CertificateDer<'static>>,
    ) -> Result<Self, BuildError> {
        let tls = tls::client_config_with(&settings.tls, native, settings.url.is_https())?;
        Self::with_tls(settings, tls)
    }

    fn with_tls(settings: &Alertmanager, tls: rustls::ClientConfig) -> Result<Self, BuildError> {
        let mut http = HttpConnector::new();
        http.enforce_http(false);
        http.set_nodelay(true);
        let connector = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(tls)
            .https_or_http()
            .enable_http1()
            .wrap_connector(http);
        let client = HyperClient::builder(TokioExecutor::new())
            .pool_timer(TokioTimer::new())
            .pool_idle_timeout(POOL_IDLE_TIMEOUT)
            .build(connector);
        Ok(Self {
            http: client,
            alerts: settings.url.alerts().parse()?,
            ready: settings.url.ready().parse()?,
            authorization: authorization(&settings.auth)?,
            timeout: settings.timeout,
            attempt_timeout: settings.attempt_timeout,
        })
    }

    /// Posts `alerts`, retrying a retryable failure, all within `alertmanager.timeout`: each
    /// attempt gets `min(attempt_timeout, what is left)`, and a retry starts only when what is left
    /// exceeds its backoff.
    ///
    /// # Errors
    ///
    /// The last attempt's [`ForwardError`], or [`ForwardError::Timeout`] when the budget ran out.
    pub async fn post_alerts(&self, alerts: &[Alert]) -> Result<(), ForwardError> {
        let body = Bytes::from(serde_json::to_vec(alerts).map_err(ForwardError::Encode)?);
        let deadline = Instant::now() + self.timeout;
        tokio::time::timeout_at(deadline, self.attempts(&body, deadline))
            .await
            .unwrap_or(Err(ForwardError::Timeout(self.timeout)))
    }

    async fn attempts(&self, body: &Bytes, deadline: Instant) -> Result<(), ForwardError> {
        let mut attempt = 1;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let share = self.attempt_timeout.min(remaining);
            let request = self.request(Method::POST, &self.alerts, Some(body.clone()));
            let error = match tokio::time::timeout(share, self.send(request)).await {
                Ok(Ok(status)) if status.is_success() => return Ok(()),
                Ok(Ok(status)) => ForwardError::Status(status),
                Ok(Err(error)) => error,
                Err(_) => ForwardError::AttemptTimeout(share),
            };
            if !error.is_retryable() || attempt >= MAX_ATTEMPTS {
                return Err(error);
            }
            let wait = backoff(attempt);
            if deadline.saturating_duration_since(Instant::now()) <= wait {
                return Err(error);
            }
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    /// Probes `/-/ready`: ready when it answers 200 within [`READY_TIMEOUT`].
    ///
    /// # Errors
    ///
    /// Why it is not ready.
    pub async fn ready(&self) -> Result<(), ForwardError> {
        let request = self.request(Method::GET, &self.ready, None);
        match tokio::time::timeout(READY_TIMEOUT, self.send(request)).await {
            Ok(Ok(StatusCode::OK)) => Ok(()),
            Ok(Ok(status)) => Err(ForwardError::Status(status)),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(ForwardError::AttemptTimeout(READY_TIMEOUT)),
        }
    }

    fn request(&self, method: Method, uri: &Uri, body: Option<Bytes>) -> Request<Full<Bytes>> {
        let has_body = body.is_some();
        let mut request = Request::new(Full::new(body.unwrap_or_default()));
        *request.method_mut() = method;
        *request.uri_mut() = uri.clone();
        let headers = request.headers_mut();
        if has_body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        if let Some(value) = &self.authorization {
            headers.insert(AUTHORIZATION, value.clone());
        }
        request
    }

    /// Sends `request` and returns the status once the response headers are in. The response,
    /// body unread, is dropped there.
    async fn send(&self, request: Request<Full<Bytes>>) -> Result<StatusCode, ForwardError> {
        self.http
            .request(request)
            .await
            .map(|response| response.status())
            .map_err(ForwardError::from_transport)
    }
}

/// The `Authorization` header of `auth`, marked sensitive so hyper never shows it.
fn authorization(auth: &Auth) -> Result<Option<HeaderValue>, BuildError> {
    let text = match auth {
        Auth::None => return Ok(None),
        Auth::Basic { username, password } => {
            use base64::Engine as _;
            let credentials = format!("{username}:{}", password.expose());
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(credentials)
            )
        }
        Auth::Bearer(token) => format!("Bearer {}", token.expose()),
    };
    let mut value = HeaderValue::from_str(&text).map_err(|_| BuildError::Credentials)?;
    value.set_sensitive(true);
    Ok(Some(value))
}
