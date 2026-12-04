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

//! The wiring: the command line, the configuration and the logger, the Alertmanager client, the
//! metrics and the HTTP server, until the shutdown signal or the server's failure.
//!
//! Exit codes: 0 after a requested shutdown (or the help), 1 for a configuration or runtime error,
//! 2 for a refused command line. The shutdown drains the requests in flight for at most
//! `server.shutdown_timeout`, and the runtime's own shutdown gets what is left of it.

use std::future::Future;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::sync::Arc;

use clock::{Clock, SystemClock};
use service_kit::http::{Lifecycle, Outcome};
use service_kit::runtime::Exit;
use tokio::time::Instant;
use tracing::{error, info, warn};

use crate::alertmanager::Client;
use crate::cli::{self, Args};
use crate::config::{self, Config, DEFAULT_PATH};
use crate::forward::Forwarder;
use crate::healthcheck::run_healthcheck;
use crate::logger;
use crate::metrics::Metrics;
use crate::server::{self, Gateway};
use crate::version::BUILD;

/// Writes `text` to stdout or stderr, ignoring a write error.
fn print(stdout: bool, text: &str) {
    let _ = if stdout {
        io::stdout().write_all(text.as_bytes())
    } else {
        io::stderr().write_all(text.as_bytes())
    };
}

/// Logs `message` with `error` as text on stderr: the logger is not set up yet.
fn early_error(message: &str, error: &dyn std::fmt::Display) {
    tracing::dispatcher::with_default(&logger::stderr_text(), || {
        error!(error = %error, "{message}");
    });
}

/// Runs gotilert on `args` (the program name first) and the `GOTILERT_` variables of
/// `environment`, until `shutdown` resolves or the server fails. `shutdown` is polled only once
/// the server listens, so a probe or a failed startup is not held up by signal handling.
pub async fn run_with<I, T>(
    args: I,
    environment: Vec<(String, String)>,
    shutdown: impl Future<Output = ()>,
) -> Exit<i32>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString>,
{
    let args: Args = match cli::parse(args) {
        Ok(args) => args,
        Err(exit) => {
            print(exit.stdout, &exit.message);
            return Exit::early(exit.code);
        }
    };
    let explicit = args.config.is_some();
    let path = args.config.unwrap_or_else(|| PathBuf::from(DEFAULT_PATH));
    if args.healthcheck {
        let code = run_healthcheck(&path, explicit, &environment, &mut io::stdout()).await;
        return Exit::early(code);
    }
    let draft = match config::load_from(&path, explicit, &environment) {
        Ok(draft) => draft,
        Err(error) => {
            early_error("cannot load the configuration", &error);
            return Exit::early(1);
        }
    };
    let settings = draft.log();
    let ignored_env = draft.ignored_env.clone();
    let config = match draft.validate() {
        Ok(config) => config,
        Err(problems) => {
            config::report_problems(&problems, settings, io::stdout, io::stderr);
            return Exit::early(1);
        }
    };
    // Installed once per process; a second run in the same process logs through the first one's.
    let _ = tracing::dispatcher::set_global_default(logger::stdout(
        config.log.format,
        config.log.level,
    ));
    info!(
        version = BUILD.version,
        commit = BUILD.commit,
        date = BUILD.date,
        path = %path.display(),
        "gotilert starting"
    );
    config::log_effective(&config);
    if config.alertmanager.sends_credentials_in_clear() {
        warn!(
            key = "alertmanager.url",
            "the Alertmanager credentials are sent over plain http: use https unless the network path is trusted"
        );
    }
    if !ignored_env.is_empty() {
        warn!(
            variables = ignored_env.join(","),
            "ignored GOTILERT_ variables without __: they are not configuration keys"
        );
    }
    serve(&config, shutdown).await
}

/// Builds the gateway for `config` and serves it until `shutdown` or a failure.
async fn serve(config: &Config, shutdown: impl Future<Output = ()>) -> Exit<i32> {
    let client = match Client::new(&config.alertmanager) {
        Ok(client) => client,
        Err(error) => {
            error!(error = %error, "cannot create the Alertmanager client");
            return Exit::early(1);
        }
    };
    let metrics = Arc::new(Metrics::new(BUILD));
    let forwarder = Forwarder::new(
        client,
        config.defaults.clone(),
        config.alertmanager.url.to_string(),
        Arc::clone(&metrics),
    );
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let gateway = Gateway::new(&config.apps, forwarder, metrics, clock);
    let listener = match server::bind(config.server.listen_address) {
        Ok(listener) => listener,
        Err(error) => {
            error!(error = %error, "cannot start the HTTP server");
            return Exit::early(1);
        }
    };
    info!(address = %config.server.listen_address, "listening");
    let timeout = config.server.shutdown_timeout;
    let lifecycle = Lifecycle::new();
    let serving = server::serve(
        listener,
        server::router(Arc::new(gateway)),
        &lifecycle,
        timeout,
    );
    tokio::pin!(serving);
    tokio::pin!(shutdown);
    let (outcome, deadline) = tokio::select! {
        outcome = &mut serving => (outcome, None),
        () = &mut shutdown => {
            info!("shutdown requested");
            let deadline = Instant::now() + timeout;
            lifecycle.stop();
            (serving.await, Some(deadline))
        }
    };
    let code = match outcome {
        Outcome::Drained => {
            info!("shutdown complete");
            0
        }
        Outcome::DeadlineExceeded => {
            warn!(
                timeout = ?timeout,
                "server.shutdown_timeout passed: the open connections were cut"
            );
            0
        }
        Outcome::ListenerFailed(error) => {
            error!(error = %error, "the HTTP server failed");
            1
        }
    };
    Exit { code, deadline }
}
