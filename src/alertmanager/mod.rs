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

//! The Alertmanager client: `POST /api/v2/alerts` with bounded retries, and the `/-/ready` probe.
//!
//! hyper-util's legacy client over rustls on ring, HTTP/1 only: it reads no proxy variable and
//! follows no redirect. Each request carries the configured credentials. The outcome of a request
//! is decided when the response headers arrive and the body is never read: a 2xx is a success, any
//! other status a failure classified by its code alone, so a body that stalls cannot change the
//! outcome, and nothing the upstream wrote (a body, a reason phrase) ever reaches a log line.

mod client;
mod error;
mod retry;
mod tls;

#[cfg(test)]
mod tests;

pub use client::{Client, READY_TIMEOUT};
pub use error::{BuildError, ForwardError};
