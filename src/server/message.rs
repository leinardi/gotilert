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

//! `POST /message`: authenticate, then read the body (at most [`MAX_BODY_BYTES`], within the body
//! timeout), parse it, forward it and answer as Gotify does.
//!
//! The token is taken from `X-Gotify-Key`, else the `token` query parameter, else
//! `Authorization: Bearer`, each trimmed; an empty one counts as absent. No token, or one no app
//! has, is a 403 before a byte of the body is read.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::body::{Body, HttpBody as _};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use http_body_util::{BodyExt as _, LengthLimitError, Limited};
use serde::Serialize;
use serde_json::{Map, Value};

use super::error::{GotifyError, JSON};
use super::{Gateway, MAX_BODY_BYTES};
use crate::gotify::{self, ParseError};

/// Gotify's token header.
const GOTIFY_KEY: HeaderName = HeaderName::from_static("x-gotify-key");

/// The scheme of an `Authorization` header carrying a token, matched in any case.
const BEARER: &str = "bearer ";

/// Gotify's answer to a message it accepted.
#[derive(Serialize)]
struct Accepted<'message> {
    id: u64,
    appid: u32,
    message: &'message str,
    #[serde(skip_serializing_if = "str::is_empty")]
    title: &'message str,
    priority: u64,
    /// RFC 3339, UTC.
    date: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    extras: &'message Map<String, Value>,
}

pub(super) async fn post(State(gateway): State<Arc<Gateway>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Some(registered) = presented_token(&parts.headers, parts.uri.query())
        .and_then(|token| gateway.apps.find(&token))
    else {
        return GotifyError::forbidden().into_response();
    };
    let content_type = match parts
        .headers
        .get(header::CONTENT_TYPE)
        .map(HeaderValue::to_str)
    {
        None => None,
        Some(Ok(content_type)) => Some(content_type),
        Some(Err(_)) => return refused(&ParseError::UnsupportedContentType),
    };
    let body = match read_body(body, gateway.body_timeout).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let message = match gotify::parse(content_type, &body) {
        Ok(message) => message,
        Err(error) => return refused(&error),
    };
    let id = gateway
        .last_id
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_add(1);
    let now = gateway.clock.now();
    if gateway
        .forwarder
        .forward(&registered.app, &message, id, now)
        .await
        .is_err()
    {
        return GotifyError::new(StatusCode::BAD_GATEWAY, "upstream delivery failed")
            .into_response();
    }
    let accepted = Accepted {
        id,
        appid: registered.id,
        message: &message.message,
        title: &message.title,
        priority: message.priority,
        date: now.to_string(),
        extras: &message.extras,
    };
    match serde_json::to_string(&accepted) {
        Ok(body) => (StatusCode::OK, [(header::CONTENT_TYPE, JSON)], body).into_response(),
        Err(_) => GotifyError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "cannot encode the answer",
        )
        .into_response(),
    }
}

/// A body that does not parse: a 400 with the reason, which names no value but the client's own.
fn refused(error: &ParseError) -> Response {
    GotifyError::new(StatusCode::BAD_REQUEST, error.to_string()).into_response()
}

/// The token the request presents, if any.
fn presented_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    let text = |value: &HeaderValue| String::from_utf8_lossy(value.as_bytes()).trim().to_owned();
    let key = headers.get(GOTIFY_KEY).map(text).unwrap_or_default();
    if !key.is_empty() {
        return Some(key);
    }
    let from_query = query
        .and_then(|query| {
            form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "token")
        })
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default();
    if !from_query.is_empty() {
        return Some(from_query);
    }
    let authorization = headers.get(header::AUTHORIZATION).map(text)?;
    let scheme = authorization.get(..BEARER.len())?;
    if !scheme.eq_ignore_ascii_case(BEARER) {
        return None;
    }
    let token = authorization.get(BEARER.len()..)?.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// The body, read to its end: a 413 past [`MAX_BODY_BYTES`] (at once when the declared length is
/// already over), a 408 when it does not arrive within `timeout`. Both close the connection,
/// since the rest of the body is left unread.
async fn read_body(body: Body, timeout: std::time::Duration) -> Result<Bytes, GotifyError> {
    let too_large =
        || GotifyError::new(StatusCode::PAYLOAD_TOO_LARGE, "the body exceeds 1 MiB").closing();
    let declared = body.size_hint().lower();
    if usize::try_from(declared).map_or(true, |declared| declared > MAX_BODY_BYTES) {
        return Err(too_large());
    }
    match tokio::time::timeout(timeout, Limited::new(body, MAX_BODY_BYTES).collect()).await {
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(error)) if error.is::<LengthLimitError>() => Err(too_large()),
        Ok(Err(_)) => {
            Err(GotifyError::new(StatusCode::BAD_REQUEST, "the body could not be read").closing())
        }
        Err(_) => Err(GotifyError::new(
            StatusCode::REQUEST_TIMEOUT,
            "the body did not arrive in time",
        )
        .closing()),
    }
}
