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

//! `alertmanager.url`: the base URL the API paths are appended to.

use std::fmt;
use std::str::FromStr;

use http::Uri;

/// The Alertmanager base URL: `http` or `https`, a host, an optional port and an optional path
/// prefix (`https://am.example:9093/alertmanager`). Credentials in it are refused: they belong in
/// `basic_auth` or `bearer_token`, where they are never logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertmanagerUrl {
    scheme: &'static str,
    authority: String,
    /// The path prefix without its trailing slash; empty for none.
    base_path: String,
}

/// Why an `alertmanager.url` was refused. The texts never quote the URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidUrl {
    /// It does not parse.
    #[error("not a URL such as http://alertmanager:9093")]
    Syntax,
    /// Its scheme is not `http` or `https`.
    #[error("the scheme must be http or https")]
    Scheme,
    /// It has no host.
    #[error("the URL must include a host")]
    Host,
    /// It carries a user name or password.
    #[error(
        "the URL must not carry credentials: set alertmanager.basic_auth or alertmanager.bearer_token"
    )]
    Credentials,
    /// It carries a query or a fragment.
    #[error("the URL must not carry a query or a fragment")]
    Query,
    /// Its explicit port is not a number from 1 to 65535.
    #[error("the port must be a number from 1 to 65535")]
    Port,
}

impl FromStr for AlertmanagerUrl {
    type Err = InvalidUrl;

    fn from_str(text: &str) -> Result<Self, InvalidUrl> {
        if text.contains('#') {
            return Err(InvalidUrl::Query);
        }
        let uri: Uri = text.trim().parse().map_err(|_| InvalidUrl::Syntax)?;
        let scheme = match uri.scheme_str().map(str::to_ascii_lowercase).as_deref() {
            Some("http") => "http",
            Some("https") => "https",
            Some(_) | None => return Err(InvalidUrl::Scheme),
        };
        let authority = uri.authority().ok_or(InvalidUrl::Host)?;
        if authority.as_str().contains('@') {
            return Err(InvalidUrl::Credentials);
        }
        if authority.host().is_empty() {
            return Err(InvalidUrl::Host);
        }
        // `http` keeps a port it cannot convert (`:65536`) in the authority but reports none, and
        // the connector would then dial the scheme's default port instead.
        let port = authority
            .as_str()
            .strip_prefix(authority.host())
            .ok_or(InvalidUrl::Syntax)?;
        if !port.is_empty() && !matches!(authority.port_u16(), Some(1..)) {
            return Err(InvalidUrl::Port);
        }
        if uri.query().is_some() {
            return Err(InvalidUrl::Query);
        }
        Ok(Self {
            scheme,
            authority: authority.as_str().to_owned(),
            base_path: uri.path().trim_end_matches('/').to_owned(),
        })
    }
}

impl AlertmanagerUrl {
    /// The URL of `path` (which starts with `/`) under the base path.
    #[must_use]
    pub fn join(&self, path: &str) -> String {
        format!(
            "{}://{}{}{path}",
            self.scheme, self.authority, self.base_path
        )
    }

    /// `<base>/api/v2/alerts`.
    #[must_use]
    pub fn alerts(&self) -> String {
        self.join("/api/v2/alerts")
    }

    /// `<base>/-/ready`.
    #[must_use]
    pub fn ready(&self) -> String {
        self.join("/-/ready")
    }

    /// Whether the scheme is `https`.
    #[must_use]
    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }
}

impl fmt::Display for AlertmanagerUrl {
    /// The base URL as configured, normalised (lower-case scheme, no trailing slash). It holds no
    /// credentials and no query, so it may be logged.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}://{}{}",
            self.scheme, self.authority, self.base_path
        )
    }
}
