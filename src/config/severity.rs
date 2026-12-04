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

//! Severities and the priority-to-severity lists.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// An alert's `severity` label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// `info`.
    Info,
    /// `warning`; `warn` in the configuration means it too.
    Warning,
    /// `critical`; `crit` in the configuration means it too.
    Critical,
}

impl Severity {
    /// The label value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A severity the configuration does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a severity (allowed: info, warning, critical)")]
pub struct UnknownSeverity;

impl FromStr for Severity {
    type Err = UnknownSeverity;

    /// `info`, `warning` or `warn`, `critical` or `crit`, in any case and with white space
    /// around it, as 1.x read them.
    fn from_str(text: &str) -> Result<Self, UnknownSeverity> {
        match text.trim().to_ascii_lowercase().as_str() {
            "info" => Ok(Self::Info),
            "warning" | "warn" => Ok(Self::Warning),
            "critical" | "crit" => Ok(Self::Critical),
            _ => Err(UnknownSeverity),
        }
    }
}

/// A `severity_from_priority` list: never empty, one severity per priority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeverityMap(BTreeMap<u64, Severity>);

impl SeverityMap {
    /// The list of `entries`; `None` when it is empty.
    #[must_use]
    pub fn new(entries: BTreeMap<u64, Severity>) -> Option<Self> {
        if entries.is_empty() {
            None
        } else {
            Some(Self(entries))
        }
    }

    /// The severity of a message with `priority`: the entry for that priority, else the closest
    /// lower one, else the lowest entry.
    #[must_use]
    pub fn severity(&self, priority: u64) -> Severity {
        self.0
            .range(..=priority)
            .next_back()
            .or_else(|| self.0.iter().next())
            .map_or(Severity::Info, |(_, severity)| *severity)
    }

    /// The entries, by priority.
    pub fn iter(&self) -> impl Iterator<Item = (u64, Severity)> + '_ {
        self.0
            .iter()
            .map(|(priority, severity)| (*priority, *severity))
    }
}
