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

//! The Gotify side: a `POST /message` body parsed into a [`Message`], and the well-known
//! `extras` mapped to annotations.
//!
//! A body is JSON (`application/json`) or a form (`application/x-www-form-urlencoded`, also
//! assumed when the request has no `Content-Type`). JSON is read strictly: its field names are
//! case-sensitive and each value must have its field's type; unknown fields are ignored, as a
//! Gotify client may send more than gotilert reads.

use serde::Deserialize;
use serde_json::{Map, Value};

mod extras;

#[cfg(test)]
mod tests;

pub use extras::annotations;

/// The priority of a message that gives none, as Gotify's.
pub const DEFAULT_PRIORITY: u64 = 5;

/// A message as gotilert reads it: trimmed, its priority defaulted.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// `message`: never empty.
    pub message: String,
    /// `title`: empty when not given.
    pub title: String,
    /// `priority`: [`DEFAULT_PRIORITY`] when not given.
    pub priority: u64,
    /// `extras` (JSON only): empty when not given.
    pub extras: Map<String, Value>,
}

/// Why a body was refused. The texts go back to the client that sent the body.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    /// A `Content-Type` that is neither JSON nor a form.
    #[error("unsupported content type: send application/json or application/x-www-form-urlencoded")]
    UnsupportedContentType,
    /// JSON that does not decode.
    #[error("invalid JSON body: {0}")]
    Json(#[from] serde_json::Error),
    /// A form `priority` that is not a whole number.
    #[error("invalid priority: want a whole number from 0")]
    InvalidPriority,
    /// No `message`, or only white space.
    #[error("message is required")]
    MessageRequired,
}

#[derive(Deserialize)]
struct JsonMessage {
    message: Option<String>,
    title: Option<String>,
    priority: Option<i64>,
    extras: Option<Map<String, Value>>,
}

/// The kinds of body gotilert reads.
enum BodyKind {
    Json,
    Form,
}

/// The kind of body a `Content-Type` names: its media type, without parameters, in any case.
fn body_kind(content_type: Option<&str>) -> Result<BodyKind, ParseError> {
    let Some(content_type) = content_type.filter(|value| !value.trim().is_empty()) else {
        return Ok(BodyKind::Form);
    };
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "application/json" => Ok(BodyKind::Json),
        "application/x-www-form-urlencoded" => Ok(BodyKind::Form),
        _ => Err(ParseError::UnsupportedContentType),
    }
}

/// Parses a `POST /message` body sent with `content_type`.
///
/// # Errors
///
/// A [`ParseError`] for an unsupported content type, a body that does not decode, a priority
/// below 0 or a missing message.
pub fn parse(content_type: Option<&str>, body: &[u8]) -> Result<Message, ParseError> {
    match body_kind(content_type)? {
        BodyKind::Json => {
            let json: JsonMessage = serde_json::from_slice(body)?;
            let priority = match json.priority {
                None => DEFAULT_PRIORITY,
                Some(priority) => {
                    u64::try_from(priority).map_err(|_| ParseError::InvalidPriority)?
                }
            };
            message(
                json.message.as_deref().unwrap_or_default(),
                json.title.as_deref().unwrap_or_default(),
                priority,
                json.extras.unwrap_or_default(),
            )
        }
        BodyKind::Form => {
            // The first value of each field counts, as 1.x read a form.
            let field = |name: &str| {
                form_urlencoded::parse(body)
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.into_owned())
                    .unwrap_or_default()
            };
            let priority = field("priority");
            let priority = match priority.trim() {
                "" => DEFAULT_PRIORITY,
                text => parse_priority(text)?,
            };
            message(&field("message"), &field("title"), priority, Map::new())
        }
    }
}

/// A form priority: decimal digits with an optional `+`, from 0 to `i64::MAX`, the range a JSON
/// priority decodes in (as 1.x's `int` in both).
fn parse_priority(text: &str) -> Result<u64, ParseError> {
    let digits = text.strip_prefix('+').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseError::InvalidPriority);
    }
    let priority: i64 = digits.parse().map_err(|_| ParseError::InvalidPriority)?;
    u64::try_from(priority).map_err(|_| ParseError::InvalidPriority)
}

fn message(
    message: &str,
    title: &str,
    priority: u64,
    extras: Map<String, Value>,
) -> Result<Message, ParseError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(ParseError::MessageRequired);
    }
    Ok(Message {
        message: message.to_owned(),
        title: title.trim().to_owned(),
        priority,
        extras,
    })
}
