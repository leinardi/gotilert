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

//! The command line's flags and refusals.

use std::path::PathBuf;

use super::{Args, parse};

fn refused(arguments: &[&str]) -> (i32, String) {
    let exit =
        parse(std::iter::once("gotilert").chain(arguments.iter().copied())).expect_err("a refusal");
    assert!(!exit.stdout, "{exit:?}");
    (exit.code, exit.message)
}

fn parsed(arguments: &[&str]) -> Args {
    parse(std::iter::once("gotilert").chain(arguments.iter().copied())).expect("valid flags")
}

#[test]
fn the_flags_parse_in_either_spelling() {
    let args = parsed(&[]);
    assert_eq!(args.config, None);
    assert!(!args.healthcheck);
    let args = parsed(&["--config", "/srv/gotilert.yaml", "--healthcheck"]);
    assert_eq!(args.config, Some(PathBuf::from("/srv/gotilert.yaml")));
    assert!(args.healthcheck);
    assert_eq!(
        parsed(&["--config=/a.yaml", "--config", "/b.yaml"]).config,
        Some(PathBuf::from("/b.yaml"))
    );
    // A path that starts with a dash is a value, not a flag.
    assert_eq!(
        parsed(&["--config", "-odd.yaml"]).config,
        Some(PathBuf::from("-odd.yaml"))
    );
}

#[test]
fn the_1x_flags_name_their_replacement() {
    for (arguments, want) in [
        (
            &["--config.file", "x.yaml"][..],
            "'--config.file' was renamed: use '--config <path>'",
        ),
        (&["-config.file=x.yaml"][..], "'--config.file' was renamed"),
        (&["--version"][..], "'--version' was removed"),
        (&["-version"][..], "'--version' was removed"),
        (
            &["--log-format=json"][..],
            "set log.format in the configuration",
        ),
        (
            &["--log-level", "debug"][..],
            "set log.level in the configuration",
        ),
        (&["--log-time"][..], "every log line has its time"),
    ] {
        let (code, message) = refused(arguments);
        assert_eq!(code, 2, "{arguments:?}");
        assert!(message.starts_with("error: "), "{message}");
        assert!(message.contains(want), "{arguments:?}: {message}");
    }
}

#[test]
fn single_dash_flags_are_refused() {
    let (code, message) = refused(&["-config", "x.yaml"]);
    assert_eq!(code, 2);
    assert_eq!(
        message,
        "error: single-dash long flags are not supported: '-config'; use '--config'\n"
    );
    let (code, message) = refused(&["-healthcheck"]);
    assert_eq!(code, 2);
    assert!(message.contains("use '--healthcheck'"), "{message}");
    let (code, message) = refused(&["-x"]);
    assert_eq!(code, 2, "{message}");
    let (code, message) = refused(&["-unknown"]);
    assert_eq!(
        (code, message.as_str()),
        (2, "error: unknown flag: '-unknown'\n")
    );
}

#[test]
fn clap_refusals_exit_2() {
    for arguments in [
        &["--unknown"][..],
        &["positional"][..],
        &["--config"][..],
        &["--healthcheck=true"][..],
    ] {
        let (code, _) = refused(arguments);
        assert_eq!(code, 2, "{arguments:?}");
    }
}

#[test]
fn the_help_goes_to_stdout_with_0() {
    let exit = parse(["gotilert", "--help"]).expect_err("the help");
    assert_eq!(exit.code, 0);
    assert!(exit.stdout);
    assert!(exit.message.contains("--config <path>"), "{}", exit.message);
    assert!(exit.message.contains("--healthcheck"), "{}", exit.message);
}
