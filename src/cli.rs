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

//! The command line: `--config <path>` and `--healthcheck`, double-dash only.
//!
//! Every argument up to `--` that starts with a single dash and is longer than one character is
//! refused before clap sees it (clap alone would read `-config` as the short cluster `-c`), and
//! the 1.x flags are refused with what replaces them. A refusal exits 2, as clap's own errors do.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{ArgAction, Parser};

/// The flags.
#[derive(Debug, Clone, PartialEq, Eq, Parser)]
#[command(
    name = "gotilert",
    bin_name = "gotilert",
    // Last value wins.
    args_override_self = true,
    disable_version_flag = true,
    disable_help_flag = true,
    about = "Gotify-compatible gateway that forwards notifications to Prometheus Alertmanager",
    long_about = None
)]
pub struct Args {
    /// The configuration file; `None` for the default, which may be missing.
    #[arg(
        long,
        value_name = "path",
        allow_hyphen_values = true,
        help = "Configuration file [default: /etc/gotilert/config.yaml]"
    )]
    pub config: Option<PathBuf>,

    /// Probe a running gotilert instead of starting one.
    #[arg(
        long,
        help = "Probe the /healthz of the gotilert serving on server.listen_address and exit 0 if \
                healthy, 1 otherwise"
    )]
    pub healthcheck: bool,

    #[arg(short = 'h', long, action = ArgAction::Help, help = "Print help")]
    help: Option<bool>,
}

/// The flags that take a separate value.
const VALUE_FLAGS: [&str; 1] = ["config"];

/// The flags that take none.
const BOOL_FLAGS: [&str; 2] = ["healthcheck", "help"];

/// The 1.x flags and why each is refused.
const RETIRED: [(&str, &str); 5] = [
    (
        "config.file",
        "'--config.file' was renamed: use '--config <path>'",
    ),
    (
        "version",
        "'--version' was removed: the version is logged at startup and exported as \
         gotilert_build_info",
    ),
    (
        "log-format",
        "'--log-format' was removed: set log.format in the configuration or GOTILERT_LOG__FORMAT",
    ),
    (
        "log-level",
        "'--log-level' was removed: set log.level in the configuration or GOTILERT_LOG__LEVEL",
    ),
    (
        "log-time",
        "'--log-time' was removed: every log line has its time",
    ),
];

/// Why parsing stopped: the text to print, where, and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exit {
    /// 0 after the help, 2 for a refused command line.
    pub code: i32,
    /// Whether the text goes to stdout (the help) rather than stderr.
    pub stdout: bool,
    /// The text, newline included.
    pub message: String,
}

/// Parses the arguments, the program name first.
///
/// # Errors
///
/// [`Exit`] after the help (code 0), or for a 1.x flag, a single-dash flag, an unknown flag, a
/// positional argument or a missing value (code 2).
pub fn parse<I, T>(arguments: I) -> Result<Args, Exit>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let arguments: Vec<OsString> = arguments.into_iter().map(Into::into).collect();
    if let Err(message) = refuse(&arguments) {
        return Err(Exit {
            code: 2,
            stdout: false,
            message: format!("error: {message}\n"),
        });
    }
    Args::try_parse_from(arguments).map_err(|error| Exit {
        code: error.exit_code(),
        stdout: !error.use_stderr(),
        message: error.render().to_string(),
    })
}

/// The pre-scan: the 1.x flags, in either spelling, and every other single-dash argument longer
/// than one character. The value after `--config` without `=` is skipped, since a path may
/// start with a dash.
fn refuse(arguments: &[OsString]) -> Result<(), String> {
    let mut skip_value = false;
    for argument in arguments.iter().skip(1) {
        if skip_value {
            skip_value = false;
            continue;
        }
        let argument = argument.to_string_lossy();
        if argument == "--" {
            break;
        }
        let (dashes, rest) = if let Some(rest) = argument.strip_prefix("--") {
            (2, rest)
        } else if let Some(rest) = argument.strip_prefix('-') {
            (1, rest)
        } else {
            continue;
        };
        let name = rest.split_once('=').map_or(rest, |(name, _)| name);
        if let Some((_, why)) = RETIRED.iter().find(|(retired, _)| *retired == name) {
            return Err((*why).to_owned());
        }
        if dashes == 2 {
            skip_value = !rest.contains('=') && VALUE_FLAGS.contains(&rest);
            continue;
        }
        if VALUE_FLAGS.contains(&name) || BOOL_FLAGS.contains(&name) {
            return Err(format!(
                "single-dash long flags are not supported: '-{name}'; use '--{name}'"
            ));
        }
        // -h is the only short flag; anything longer is a 1.x single-dash flag.
        if rest.chars().count() > 1 {
            return Err(format!("unknown flag: '-{name}'"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
