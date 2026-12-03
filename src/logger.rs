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

//! The logger: tracing's text or JSON format at the configured level, with UTC timestamps,
//! writing to stdout, built with rust-common's `tracing-setup` with the target and the JSON span
//! fields hidden. The dependency crates' records below info are dropped (hyper, rustls and the
//! connection pool log at debug), so `log.level: debug` shows gotilert's own records.
//!
//! What may never be logged: a token, a password, a bearer token, the content of a secret file,
//! and anything the upstream sent (a body or a reason phrase can echo request headers).

use std::fmt;
use std::str::FromStr;

use tracing::{Dispatch, Level, Metadata};
use tracing_setup::Options;
use tracing_setup::tracing_subscriber::fmt::MakeWriter;
use tracing_setup::tracing_subscriber::fmt::writer::MakeWriterExt as _;

/// A `log.format` or `log.level` the logger does not have. Neither error quotes the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LogError {
    /// A `log.format` other than `text` or `json`.
    #[error("unknown log format (want text or json)")]
    UnknownFormat,
    /// A `log.level` other than `debug`, `info`, `warn` or `error`.
    #[error("unknown log level (want debug, info, warn or error)")]
    UnknownLevel,
}

/// The `log.format` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// tracing's text lines.
    Text,
    /// One JSON object per line, the fields at the top level.
    Json,
}

impl Format {
    /// The configuration's spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Format {
    type Err = LogError;

    /// Only the two documented lower-case values.
    fn from_str(text: &str) -> Result<Self, LogError> {
        match text {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            _ => Err(LogError::UnknownFormat),
        }
    }
}

/// The minimum level a `log.level` value names; only the four documented lower-case values.
///
/// # Errors
///
/// [`LogError::UnknownLevel`] for any other value.
pub fn parse_level(text: &str) -> Result<Level, LogError> {
    match text {
        "debug" => Ok(Level::DEBUG),
        "info" => Ok(Level::INFO),
        "warn" => Ok(Level::WARN),
        "error" => Ok(Level::ERROR),
        _ => Err(LogError::UnknownLevel),
    }
}

/// A logger writing to stdout with `format` at `level`.
#[must_use]
pub fn stdout(format: Format, level: Level) -> Dispatch {
    to_writer(std::io::stdout, format, level)
}

/// [`stdout`] writing to `writer` instead.
#[must_use]
pub fn to_writer<W>(writer: W, format: Format, level: Level) -> Dispatch
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    build(writer, format, level)
}

/// The text logger at info on stderr, for when the configuration cannot provide one: its log
/// settings are invalid, or it could not be loaded at all.
#[must_use]
pub fn stderr_text() -> Dispatch {
    text_to(std::io::stderr)
}

/// [`stderr_text`] writing to `writer` instead.
#[must_use]
pub fn text_to<W>(writer: W) -> Dispatch
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    build(writer, Format::Text, Level::INFO)
}

/// Whether a record is written: gotilert's own at any enabled level, a dependency's at info or
/// above.
fn shown(metadata: &Metadata<'_>) -> bool {
    let target = metadata.target();
    let own = target == "gotilert" || target.starts_with("gotilert::");
    own || *metadata.level() <= Level::INFO
}

/// rust-common's subscriber, without the target and the JSON span fields, its writer dropping
/// the dependency crates' records below info.
fn build<W>(writer: W, format: Format, level: Level) -> Dispatch
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    let format = match format {
        Format::Text => tracing_setup::Format::Text,
        Format::Json => tracing_setup::Format::Json,
    };
    tracing_setup::build(
        writer.with_filter(shown),
        format,
        level,
        Options::new().target(false).span_fields(false),
    )
}

#[cfg(test)]
mod tests;
