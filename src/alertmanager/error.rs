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

//! What can go wrong talking to Alertmanager, and which of it is worth a retry.

use std::error::Error as StdError;
use std::fmt::{self, Write as _};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use http::StatusCode;

/// Why a forward (or a readiness probe) failed. No variant holds anything the upstream wrote: a
/// status is kept as its code, and its reason is the standard one for that code.
#[derive(Debug)]
pub enum ForwardError {
    /// Alertmanager answered with a status that is not 2xx.
    Status(StatusCode),
    /// One attempt got no answer within its share of the budget.
    AttemptTimeout(Duration),
    /// The whole forward, retries and backoff included, ran out of `alertmanager.timeout`.
    Timeout(Duration),
    /// The TLS handshake failed: an untrusted or mismatched certificate, or a server that does not
    /// speak TLS. A retry would fail the same way.
    Tls(rustls::Error),
    /// The connection could not be made or broke.
    Transport(hyper_util::client::legacy::Error),
    /// The alerts could not be encoded.
    Encode(serde_json::Error),
}

impl ForwardError {
    /// Whether another attempt may succeed: a timed-out attempt, a transport failure, `429` and
    /// `5xx`. A TLS failure, another status and the end of the budget are final.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Status(status) => {
                *status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
            }
            Self::AttemptTimeout(_) | Self::Transport(_) => true,
            Self::Timeout(_) | Self::Tls(_) | Self::Encode(_) => false,
        }
    }

    /// The status Alertmanager answered, for a status failure.
    #[must_use]
    pub const fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status(status) => Some(*status),
            Self::AttemptTimeout(_)
            | Self::Timeout(_)
            | Self::Tls(_)
            | Self::Transport(_)
            | Self::Encode(_) => None,
        }
    }

    /// A transport error, or the TLS error inside it.
    pub(super) fn from_transport(error: hyper_util::client::legacy::Error) -> Self {
        match find_tls(&error) {
            Some(tls) => Self::Tls(tls.clone()),
            None => Self::Transport(error),
        }
    }
}

impl fmt::Display for ForwardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(status) => write!(
                formatter,
                "Alertmanager answered {} {}",
                status.as_u16(),
                status.canonical_reason().unwrap_or("(non-standard status)")
            ),
            Self::AttemptTimeout(after) => {
                write!(formatter, "no answer within {}ms", after.as_millis())
            }
            Self::Timeout(after) => write!(
                formatter,
                "no successful answer within alertmanager.timeout ({}ms)",
                after.as_millis()
            ),
            Self::Tls(error) => write!(formatter, "TLS: {error}"),
            Self::Transport(error) => formatter.write_str(&chain(error)),
            Self::Encode(error) => write!(formatter, "cannot encode the alerts: {error}"),
        }
    }
}

impl StdError for ForwardError {}

/// `error` and its sources, joined by `: `.
fn chain(error: &(dyn StdError + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let _ = write!(text, ": {cause}");
        source = cause.source();
    }
    text
}

/// The rustls error in `error`'s sources. hyper-util wraps rustls's `io::Error` in a second
/// `io::Error`, and `source()` skips an `io::Error`'s own payload, so the walk looks inside every
/// `io::Error` through `get_ref` as well.
fn find_tls<'error>(error: &'error (dyn StdError + 'static)) -> Option<&'error rustls::Error> {
    let mut next = Some(error);
    while let Some(current) = next {
        if let Some(tls) = current.downcast_ref::<rustls::Error>() {
            return Some(tls);
        }
        if let Some(io) = current.downcast_ref::<io::Error>()
            && let Some(inner) = io.get_ref()
            && let Some(tls) = find_tls(inner)
        {
            return Some(tls);
        }
        next = current.source();
    }
    None
}

/// Why the client could not be built.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError {
    /// `alertmanager.tls_config.ca_file` cannot be read or holds no certificate.
    #[error("alertmanager.tls_config.ca_file {}: {why}", path.display())]
    CaFile {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        why: String,
    },
    /// rustls refused the TLS settings.
    #[error("TLS settings: {0}")]
    Tls(#[from] rustls::Error),
    /// The URL is `https` and no certificate is trusted: the system's store is empty or could not
    /// be read, and no `ca_file` is set.
    #[error(
        "no trusted certificate for HTTPS: the system's store is empty or unreadable; set \
         alertmanager.tls_config.ca_file"
    )]
    NoRoots,
    /// The credentials hold a character an HTTP header cannot carry (a control character).
    #[error("the Alertmanager credentials hold a character an HTTP header cannot carry")]
    Credentials,
    /// An endpoint URL does not parse as a request URI.
    #[error("alertmanager.url: {0}")]
    Url(#[from] http::uri::InvalidUri),
}
