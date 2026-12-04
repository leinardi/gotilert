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

//! The logger's settings and its dependency filter.

use tracing::Level;
use tracing_setup::testing::Capture;

use super::{Format, LogError, parse_level, to_writer};

#[test]
fn settings_parse_only_their_documented_values() {
    assert_eq!("text".parse::<Format>(), Ok(Format::Text));
    assert_eq!("json".parse::<Format>(), Ok(Format::Json));
    assert_eq!("plain".parse::<Format>(), Err(LogError::UnknownFormat));
    assert_eq!("JSON".parse::<Format>(), Err(LogError::UnknownFormat));
    assert_eq!(parse_level("debug"), Ok(Level::DEBUG));
    assert_eq!(parse_level("warn"), Ok(Level::WARN));
    assert_eq!(parse_level("fatal"), Err(LogError::UnknownLevel));
}

#[test]
fn dependency_records_below_info_are_dropped() {
    let capture = Capture::default();
    let dispatch = to_writer(capture.clone(), Format::Json, Level::DEBUG);
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::debug!(target: "hyper_util::client", "pooled");
        tracing::info!(target: "hyper_util::client", "dependency info");
        tracing::debug!("own debug");
    });
    let messages: Vec<String> = capture
        .json_lines()
        .iter()
        .map(|line| line["message"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(messages, ["dependency info", "own debug"]);
}
