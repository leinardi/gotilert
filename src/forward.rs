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

//! The forwarder: one message becomes one alert, posted to Alertmanager, counted, and on failure
//! logged with the app, the upstream and what went wrong. Nothing the upstream sent is logged: a
//! failed status is logged as its code and the standard reason for it.

use std::sync::Arc;

use jiff::Timestamp;
use tracing::error;

use crate::alert;
use crate::alertmanager::{Client, ForwardError};
use crate::config::{App, Defaults};
use crate::gotify::Message;
use crate::metrics::Metrics;

/// Turns messages into alerts and posts them.
#[derive(Debug)]
pub struct Forwarder {
    client: Client,
    defaults: Defaults,
    /// `alertmanager.url`, as logged: it holds no credentials (the URL refuses them).
    upstream: String,
    metrics: Arc<Metrics>,
}

impl Forwarder {
    /// A forwarder posting through `client` to `upstream`, with `defaults` for what an app
    /// does not set.
    #[must_use]
    pub fn new(
        client: Client,
        defaults: Defaults,
        upstream: String,
        metrics: Arc<Metrics>,
    ) -> Self {
        Self {
            client,
            defaults,
            upstream,
            metrics,
        }
    }

    /// Posts `message` of `app` as the alert numbered `id`, starting at `now`.
    ///
    /// # Errors
    ///
    /// Why the alert was not delivered, already logged and counted.
    pub async fn forward(
        &self,
        app: &App,
        message: &Message,
        id: u64,
        now: Timestamp,
    ) -> Result<(), ForwardError> {
        let alert = alert::build(&self.defaults, app, message, id, now);
        match self.client.post_alerts(std::slice::from_ref(&alert)).await {
            Ok(()) => {
                self.metrics.forwarded(&app.name);
                Ok(())
            }
            Err(failure) => {
                self.metrics.upstream_failure(&app.name);
                if let Some(status) = failure.status() {
                    error!(
                        app = %app.name,
                        upstream = %self.upstream,
                        status = status.as_u16(),
                        reason = status.canonical_reason().unwrap_or("(non-standard status)"),
                        "forward to Alertmanager failed"
                    );
                } else {
                    error!(
                        app = %app.name,
                        upstream = %self.upstream,
                        error = %failure,
                        "forward to Alertmanager failed"
                    );
                }
                Err(failure)
            }
        }
    }

    /// Probes Alertmanager's readiness.
    ///
    /// # Errors
    ///
    /// Why it is not ready.
    pub async fn ready(&self) -> Result<(), ForwardError> {
        self.client.ready().await
    }
}
