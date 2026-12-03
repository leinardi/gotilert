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

//! The configuration's log lines: one error per problem, and the effective configuration at
//! startup.

use tracing_setup::tracing_subscriber::fmt::MakeWriter;

use super::{Config, Log, Problem, effective};
use crate::logger;

const PROBLEM_MESSAGE: &str = "invalid configuration";
const EFFECTIVE_MESSAGE: &str = "configuration";

/// Logs every problem as one error line with `key`, `source` and `rule` fields, through a logger
/// built from the log settings on `stdout`. When those settings are themselves in doubt (a problem
/// on a `log` key, or none decoded), the lines are written as text to `stderr` instead.
pub fn report_problems<Out, Err>(
    problems: &[Problem],
    settings: Option<Log>,
    stdout: Out,
    stderr: Err,
) where
    Out: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
    Err: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    let dispatch = match settings {
        Some(settings) if !problems.iter().any(Problem::is_log_problem) => {
            logger::to_writer(stdout, settings.format, settings.level)
        }
        Some(_) | None => logger::text_to(stderr),
    };
    tracing::dispatcher::with_default(&dispatch, || {
        for problem in problems {
            tracing::error!(
                key = problem.key.as_str(),
                source = %problem.source,
                rule = problem.rule.as_str(),
                "{PROBLEM_MESSAGE}"
            );
        }
    });
}

/// Logs the effective configuration at info through the current logger. No secret is in it.
pub fn log_effective(config: &Config) {
    let effective = effective(config);
    tracing::info!(
        listen_address = effective.listen_address,
        shutdown_timeout = effective.shutdown_timeout,
        log_format = effective.log_format,
        log_level = effective.log_level,
        alertmanager_url = effective.alertmanager_url,
        alertmanager_timeout = effective.alertmanager_timeout,
        alertmanager_attempt_timeout = effective.alertmanager_attempt_timeout,
        alertmanager_auth = effective.alertmanager_auth,
        alertmanager_ca_file = effective.alertmanager_ca_file,
        alertmanager_insecure_skip_verify = effective.alertmanager_insecure_skip_verify,
        alertname = effective.alertname,
        ttl = effective.ttl,
        apps = effective.apps,
        "{EFFECTIVE_MESSAGE}"
    );
}
