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

//! The effective configuration for the startup line: every setting that is not a secret, so a
//! secret is never even passed to the logger.

use std::time::Duration;

use super::{Auth, Config};

/// The startup line's fields, rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    /// `server.listen_address`.
    pub listen_address: String,
    /// `server.shutdown_timeout`.
    pub shutdown_timeout: String,
    /// `log.format`.
    pub log_format: String,
    /// `log.level`.
    pub log_level: String,
    /// `alertmanager.url` (no credentials or query: the URL refuses them).
    pub alertmanager_url: String,
    /// `alertmanager.timeout`.
    pub alertmanager_timeout: String,
    /// `alertmanager.attempt_timeout`.
    pub alertmanager_attempt_timeout: String,
    /// The kind of credentials: `none`, `basic` or `bearer`; never the credentials.
    pub alertmanager_auth: &'static str,
    /// `alertmanager.tls_config.ca_file`, or empty.
    pub alertmanager_ca_file: String,
    /// `alertmanager.tls_config.insecure_skip_verify`.
    pub alertmanager_insecure_skip_verify: bool,
    /// `defaults.alertname`.
    pub alertname: String,
    /// `defaults.ttl`.
    pub ttl: String,
    /// The app names, in order; never their tokens.
    pub apps: String,
}

/// The effective configuration of `config`.
#[must_use]
pub fn effective(config: &Config) -> Effective {
    let alertmanager = &config.alertmanager;
    Effective {
        listen_address: config.server.listen_address.to_string(),
        shutdown_timeout: duration(config.server.shutdown_timeout),
        log_format: config.log.format.as_str().to_owned(),
        log_level: config.log.level.as_str().to_ascii_lowercase(),
        alertmanager_url: alertmanager.url.to_string(),
        alertmanager_timeout: duration(alertmanager.timeout),
        alertmanager_attempt_timeout: duration(alertmanager.attempt_timeout),
        alertmanager_auth: match alertmanager.auth {
            Auth::None => "none",
            Auth::Basic { .. } => "basic",
            Auth::Bearer(_) => "bearer",
        },
        alertmanager_ca_file: alertmanager
            .tls
            .ca_file
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        alertmanager_insecure_skip_verify: alertmanager.tls.insecure_skip_verify,
        alertname: config.defaults.alertname.clone(),
        ttl: duration(config.defaults.ttl),
        apps: format!(
            "[{}]",
            config
                .apps
                .iter()
                .map(|app| app.name.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        ),
    }
}

/// A duration in jiff's friendly form (`5s`, `1m 30s`).
fn duration(value: Duration) -> String {
    jiff::SignedDuration::try_from(value)
        .map_or_else(|_| format!("{value:?}"), config_layer::text::duration)
}
