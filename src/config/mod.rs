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

//! gotilert's configuration: an optional YAML file, then the `GOTILERT_` environment variables,
//! each overriding only the keys it sets. It only reads: nothing here writes a file, and the
//! configuration is loaded once at startup.
//!
//! [`load`] reads the file and the environment into a [`Draft`], collecting one [`Problem`] per
//! key that does not decode; [`Draft::validate`] applies the cross-key rules, reads the secret
//! files and yields the [`Config`]. Any problem is fatal: the process reports every one and exits
//! before it opens the listener.
//!
//! A problem names the key by its schema path (`apps[2].token_file`), where its value came from (a
//! file location, an environment variable's name or a secret file's path) and the rule it broke;
//! never the value itself, which may be a token or a password written under the wrong key.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

pub use config_layer::Source;
use tracing::Level;

use crate::logger::Format;

mod decode;
mod effective;
mod listen;
mod load;
mod report;
mod severity;
mod url;
mod validate;

#[cfg(test)]
mod tests;

pub use decode::UNKNOWN_KEY;
pub use effective::{Effective, effective};
pub use listen::ListenAddress;
pub use load::{DEFAULT_PATH, Draft, ENV_PREFIX, LoadError, load, load_from};
pub use report::{log_effective, report_problems};
pub use severity::{Severity, SeverityMap};
pub use url::AlertmanagerUrl;

/// The alert name of an app with none of its own, when `defaults.alertname` is not set either.
pub const DEFAULT_ALERT_NAME: &str = "GotilertNotification";

/// The labels an alert carries besides the computed ones, by name.
pub type Labels = BTreeMap<String, String>;

/// One key that broke one rule. A problem is logged as one line with these three attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The key path, such as `server.listen_address` or `apps[1].token_file`, rendered only from
    /// the schema's own names and list indexes: a key the schema does not know is reported under
    /// its known parent, never by its name.
    pub key: String,
    /// Where the value came from.
    pub source: Source,
    /// The rule it broke, in gotilert's words.
    pub rule: String,
}

impl Problem {
    /// A problem with `key`, at `source`.
    pub(crate) fn new(key: impl Into<String>, source: Source, rule: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            source,
            rule: rule.into(),
        }
    }

    /// Whether the problem is on a `log` key. The log settings themselves are then in doubt, so
    /// the problems are reported as text on stderr.
    #[must_use]
    pub fn is_log_problem(&self) -> bool {
        self.key == "log" || self.key.starts_with("log.")
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {} ({})", self.key, self.rule, self.source)
    }
}

/// A secret from the configuration: a token, a password or a bearer token. Its `Debug` and
/// `Display` never show it; [`Secret::expose`] is the one way to read it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps `value`.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The secret itself, for the one place that sends or compares it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(<redacted>)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

/// The whole configuration, validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The `server.*` keys.
    pub server: Server,
    /// The `log.*` keys.
    pub log: Log,
    /// The `alertmanager.*` keys.
    pub alertmanager: Alertmanager,
    /// The `defaults.*` keys.
    pub defaults: Defaults,
    /// The `apps` list: every app that may post messages, each with its own token.
    pub apps: Vec<App>,
}

/// The `server.*` keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Server {
    /// `server.listen_address`; `:8008` when unset.
    pub listen_address: ListenAddress,
    /// `server.shutdown_timeout`: how long the drain of the open connections may take; 10s when
    /// unset.
    pub shutdown_timeout: Duration,
}

/// The `log.*` keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Log {
    /// `log.format`: `text` (the default) or `json`.
    pub format: Format,
    /// `log.level`: `debug`, `info` (the default), `warn` or `error`.
    pub level: Level,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            format: Format::Text,
            level: Level::INFO,
        }
    }
}

/// The `alertmanager.*` keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alertmanager {
    /// `alertmanager.url`: the base URL, its path kept as the prefix of the API paths.
    pub url: AlertmanagerUrl,
    /// `alertmanager.timeout`: the whole forward of one message, retries and backoff included;
    /// 5s when unset.
    pub timeout: Duration,
    /// `alertmanager.attempt_timeout`: one HTTP attempt; `min(2s, timeout)` when unset.
    pub attempt_timeout: Duration,
    /// The credentials sent with every request.
    pub auth: Auth,
    /// `alertmanager.tls_config.*`.
    pub tls: Tls,
}

impl Alertmanager {
    /// Whether credentials go to Alertmanager over plain HTTP, readable on the network path.
    #[must_use]
    pub fn sends_credentials_in_clear(&self) -> bool {
        !self.url.is_https() && !matches!(self.auth, Auth::None)
    }
}

/// The credentials sent to Alertmanager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    /// None.
    None,
    /// `alertmanager.basic_auth`.
    Basic {
        /// `username`.
        username: String,
        /// `password`, or the content of `password_file`.
        password: Secret,
    },
    /// `alertmanager.bearer_token`, or the content of `alertmanager.bearer_token_file`.
    Bearer(Secret),
}

/// The `alertmanager.tls_config.*` keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tls {
    /// `ca_file`: a PEM bundle trusted besides the system's roots.
    pub ca_file: Option<std::path::PathBuf>,
    /// `insecure_skip_verify`: accept any certificate (its signature still checked).
    pub insecure_skip_verify: bool,
}

/// The `defaults.*` keys: what an app does not set for itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaults {
    /// `defaults.alertname`; [`DEFAULT_ALERT_NAME`] when unset or blank.
    pub alertname: String,
    /// `defaults.ttl`: how long after a message its alert ends.
    pub ttl: Duration,
    /// `defaults.labels`.
    pub labels: Labels,
    /// `defaults.severity_from_priority`.
    pub severity_from_priority: SeverityMap,
}

/// One `apps` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// `name`: the `app` label of its alerts.
    pub name: String,
    /// `token`, or the content of `token_file`: what a client sends to post as this app.
    pub token: Secret,
    /// `alertname`, when set and not blank; `defaults.alertname` otherwise.
    pub alertname: Option<String>,
    /// `labels`, laid over `defaults.labels`.
    pub labels: Labels,
    /// `severity_from_priority`, when set and not empty: it then replaces the defaults' list
    /// wholesale.
    pub severity_from_priority: Option<SeverityMap>,
}
