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

//! `server.listen_address`: an IP literal or nothing (every interface), and a port.

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::str::FromStr;

/// Where the server listens: `:8008` (every interface, IPv4 and IPv6), `127.0.0.1:8008` or
/// `[::1]:8008`. A host name is refused: the address is bound, not resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListenAddress {
    /// The interface's address; `None` for every interface.
    pub host: Option<IpAddr>,
    /// The port, never 0.
    pub port: u16,
}

/// A `server.listen_address` that is not an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "not a listen address such as :8008, 127.0.0.1:8008 or [::1]:8008 (a port from 1 to 65535)"
)]
pub struct InvalidListenAddress;

impl FromStr for ListenAddress {
    type Err = InvalidListenAddress;

    fn from_str(text: &str) -> Result<Self, InvalidListenAddress> {
        let (host, port) = text.rsplit_once(':').ok_or(InvalidListenAddress)?;
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(InvalidListenAddress);
        }
        let port: u16 = port.parse().map_err(|_| InvalidListenAddress)?;
        if port == 0 {
            return Err(InvalidListenAddress);
        }
        let host = if host.is_empty() {
            None
        } else if let Some(inner) = host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            Some(IpAddr::V6(
                inner
                    .parse::<Ipv6Addr>()
                    .map_err(|_| InvalidListenAddress)?,
            ))
        } else if host.contains(':') {
            return Err(InvalidListenAddress);
        } else {
            Some(IpAddr::V4(host.parse().map_err(|_| InvalidListenAddress)?))
        };
        Ok(Self { host, port })
    }
}

impl fmt::Display for ListenAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.host {
            None => write!(formatter, ":{}", self.port),
            Some(IpAddr::V4(address)) => write!(formatter, "{address}:{}", self.port),
            Some(IpAddr::V6(address)) => write!(formatter, "[{address}]:{}", self.port),
        }
    }
}

impl Default for ListenAddress {
    /// `:8008`.
    fn default() -> Self {
        Self {
            host: None,
            port: 8008,
        }
    }
}
