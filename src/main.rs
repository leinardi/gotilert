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

//! The gotilert binary: runs the gateway on a runtime of its own and returns its exit code.
//! Until the cutover the image still ships the Go binary.

use std::io::Write as _;
use std::process::ExitCode;

use gotilert::run::run_with;
use service_kit::runtime::{build_runtime, run_until_exit};
use service_kit::signal::lazy_shutdown_signal;

/// Builds the runtime by hand, rather than with `#[tokio::main]`, so its shutdown is bounded by
/// what is left of `server.shutdown_timeout`: dropping a runtime waits for its blocking tasks,
/// with no bound at all. The SIGINT and SIGTERM handlers are installed only once the server
/// listens, so a signal during startup still terminates the process.
fn main() -> ExitCode {
    let runtime = match build_runtime(None) {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "tokio runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    let code = run_until_exit(runtime, || {
        run_with(
            std::env::args_os(),
            config_layer::process_environment(),
            lazy_shutdown_signal(),
        )
    });
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
