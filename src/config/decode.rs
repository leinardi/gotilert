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

//! The walker: the untyped tree into a [`Draft`], one problem per key that does not decode. Every
//! mapping's keys are checked against the schema's own names; a key that is not one is reported
//! under its parent, at its value's location, without its name (in a 1.x file the keys under
//! `apps` are tokens). A key written without a value is reported where the walker meets it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use config_layer::{Map, Node, Raw, Source, TypeError, Typing};
use jiff::SignedDuration;
use tracing::Level;

use super::listen::ListenAddress;
use super::severity::Severity;
use super::{Labels, Problem, Secret};
use crate::logger::{self, Format};

/// The sections: mappings that hold keys.
pub(super) const SECTIONS: [&str; 6] = [
    "server",
    "log",
    "alertmanager",
    "alertmanager.basic_auth",
    "alertmanager.tls_config",
    "defaults",
];

/// The scalar keys the environment may set (besides `defaults.labels.<name>`).
pub(super) const ENV_KEYS: [&str; 16] = [
    "server.listen_address",
    "server.shutdown_timeout",
    "log.format",
    "log.level",
    "alertmanager.url",
    "alertmanager.timeout",
    "alertmanager.attempt_timeout",
    "alertmanager.basic_auth.username",
    "alertmanager.basic_auth.password",
    "alertmanager.basic_auth.password_file",
    "alertmanager.bearer_token",
    "alertmanager.bearer_token_file",
    "alertmanager.tls_config.ca_file",
    "alertmanager.tls_config.insecure_skip_verify",
    "defaults.alertname",
    "defaults.ttl",
];

/// The list keys, which the environment cannot set.
/// The start of the rule an unknown key breaks, reported under its known parent: `--healthcheck`
/// tells a `server` section with only such keys, whose address is still usable, from one that
/// did not decode (null or not a mapping), which leaves none.
pub const UNKNOWN_KEY: &str = "unknown key under";

pub(super) const ENV_LIST_KEYS: [&str; 2] = ["apps", "defaults.severity_from_priority"];

const ROOT_KEYS: [&str; 5] = ["server", "log", "alertmanager", "defaults", "apps"];
const SERVER_KEYS: [&str; 2] = ["listen_address", "shutdown_timeout"];
const LOG_KEYS: [&str; 2] = ["format", "level"];
const ALERTMANAGER_KEYS: [&str; 7] = [
    "url",
    "timeout",
    "attempt_timeout",
    "basic_auth",
    "bearer_token",
    "bearer_token_file",
    "tls_config",
];
const BASIC_AUTH_KEYS: [&str; 3] = ["username", "password", "password_file"];
const TLS_KEYS: [&str; 2] = ["ca_file", "insecure_skip_verify"];
const DEFAULTS_KEYS: [&str; 4] = ["alertname", "ttl", "labels", "severity_from_priority"];
const APP_KEYS: [&str; 6] = [
    "name",
    "token",
    "token_file",
    "alertname",
    "labels",
    "severity_from_priority",
];
const SEVERITY_KEYS: [&str; 2] = ["priority", "severity"];

const RULE_NULL: &str = "key has no value: write a value or remove the key";

/// A key's parent as a problem names it: the path, or `the top level`.
pub(super) fn render_parent(parent: &str) -> String {
    if parent.is_empty() {
        "the top level".to_owned()
    } else {
        parent.to_owned()
    }
}

/// A decoded value with where it came from, for the rules that span keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field<T> {
    /// The value.
    pub value: T,
    /// Where it came from.
    pub source: Source,
}

/// One `severity_from_priority` list: its entries by priority (possibly none) and where the list
/// is.
pub(super) type SeverityList = Field<BTreeMap<u64, Severity>>;

/// One `apps` entry as decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AppDraft {
    pub index: usize,
    pub source: Source,
    pub name: Option<Field<String>>,
    pub token: Option<Field<Secret>>,
    pub token_file: Option<Field<PathBuf>>,
    pub alertname: Option<String>,
    pub labels: Option<Labels>,
    pub severity_from_priority: Option<SeverityList>,
}

/// `alertmanager.basic_auth` as decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BasicAuthDraft {
    pub source: Source,
    pub username: Option<Field<String>>,
    pub password: Option<Field<Secret>>,
    pub password_file: Option<Field<PathBuf>>,
}

/// The configuration as decoded, before the rules that span keys and before the secret files are
/// read: every key that decoded, and the problems of those that did not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Draft {
    /// `server.listen_address`, when it decoded; the healthcheck reads it even when other keys
    /// have problems.
    pub listen_address: Option<ListenAddress>,
    pub(super) shutdown_timeout: Option<Field<SignedDuration>>,
    pub(super) log_format: Option<Format>,
    pub(super) log_level: Option<Level>,
    pub(super) url: Option<Field<String>>,
    pub(super) timeout: Option<Field<SignedDuration>>,
    pub(super) attempt_timeout: Option<Field<SignedDuration>>,
    pub(super) basic_auth: Option<BasicAuthDraft>,
    pub(super) bearer_token: Option<Field<Secret>>,
    pub(super) bearer_token_file: Option<Field<PathBuf>>,
    pub(super) ca_file: Option<Field<PathBuf>>,
    pub(super) insecure_skip_verify: Option<bool>,
    pub(super) alertname: Option<String>,
    pub(super) ttl: Option<Field<SignedDuration>>,
    pub(super) labels: Option<Labels>,
    pub(super) severity_from_priority: Option<SeverityList>,
    pub(super) apps: Vec<AppDraft>,
    /// The keys that could not be decoded, sorted by key.
    pub problems: Vec<Problem>,
    /// The `GOTILERT_` variables without `__`, which are therefore not configuration keys,
    /// sorted. Their values are never kept.
    pub ignored_env: Vec<String>,
}

impl Draft {
    /// The log settings, when both decoded or were left unset; `None` when either has a problem,
    /// so the problems are reported on stderr.
    #[must_use]
    pub fn log(&self) -> Option<super::Log> {
        if self.problems.iter().any(Problem::is_log_problem) {
            return None;
        }
        let defaults = super::Log::default();
        Some(super::Log {
            format: self.log_format.unwrap_or(defaults.format),
            level: self.log_level.unwrap_or(defaults.level),
        })
    }
}

/// Walks `tree`, read from `file` and the environment, into a [`Draft`].
pub(super) fn decode(tree: &Map, file: &Path) -> Draft {
    let mut walker = Walker {
        file,
        typing: Typing::strict(),
        problems: Vec::new(),
    };
    let mut draft = Draft::default();
    walker.unknown_keys(tree, "", &ROOT_KEYS);
    if let Some(server) = walker.section(tree, "server", &SERVER_KEYS) {
        draft.listen_address = walker.parsed(server, "server.listen_address");
        draft.shutdown_timeout = walker.duration(server, "server.shutdown_timeout");
    }
    if let Some(log) = walker.section(tree, "log", &LOG_KEYS) {
        draft.log_format = walker.parsed(log, "log.format");
        draft.log_level = walker.level(log, "log.level");
    }
    if let Some(alertmanager) = walker.section(tree, "alertmanager", &ALERTMANAGER_KEYS) {
        draft.url = walker.field(alertmanager, "alertmanager.url", Typing::text);
        draft.timeout = walker.duration(alertmanager, "alertmanager.timeout");
        draft.attempt_timeout = walker.duration(alertmanager, "alertmanager.attempt_timeout");
        draft.bearer_token = walker.secret(alertmanager, "alertmanager.bearer_token");
        draft.bearer_token_file = walker.path(alertmanager, "alertmanager.bearer_token_file");
        if let Some((auth, source)) =
            walker.section_at(alertmanager, "alertmanager.basic_auth", &BASIC_AUTH_KEYS)
        {
            draft.basic_auth = Some(BasicAuthDraft {
                source,
                username: walker.field(auth, "alertmanager.basic_auth.username", Typing::text),
                password: walker.secret(auth, "alertmanager.basic_auth.password"),
                password_file: walker.path(auth, "alertmanager.basic_auth.password_file"),
            });
        }
        if let Some(tls) = walker.section(alertmanager, "alertmanager.tls_config", &TLS_KEYS) {
            draft.ca_file = walker.path(tls, "alertmanager.tls_config.ca_file");
            draft.insecure_skip_verify = walker
                .field(
                    tls,
                    "alertmanager.tls_config.insecure_skip_verify",
                    Typing::boolean,
                )
                .map(|flag| flag.value);
        }
    }
    if let Some(defaults) = walker.section(tree, "defaults", &DEFAULTS_KEYS) {
        draft.alertname = walker
            .field(defaults, "defaults.alertname", Typing::text)
            .map(|name| name.value);
        draft.ttl = walker.duration(defaults, "defaults.ttl");
        draft.labels = walker.labels(defaults, "defaults.labels");
        draft.severity_from_priority =
            walker.severity_list(defaults, "defaults.severity_from_priority");
    }
    if let Some(apps) = tree.get("apps") {
        draft.apps = walker.apps(apps);
    }
    draft.problems = walker.problems;
    draft
}

struct Walker<'file> {
    file: &'file Path,
    typing: Typing,
    problems: Vec<Problem>,
}

impl Walker<'_> {
    fn push(&mut self, problem: Problem) {
        self.problems.push(problem);
    }

    fn source(&self, node: &Node) -> Source {
        Source::of(node, self.file)
    }

    /// The last segment of a dotted key: its name in its parent mapping.
    fn name(key: &str) -> &str {
        key.rsplit_once('.').map_or(key, |(_, name)| name)
    }

    /// Reports every key of `map` (at `parent`) that is not one of `known`.
    fn unknown_keys(&mut self, map: &Map, parent: &str, known: &[&str]) {
        for (name, node) in map {
            if !known.contains(&name.as_str()) {
                let parent = render_parent(parent);
                let problem = Problem::new(
                    parent.clone(),
                    self.source(node),
                    format!("{UNKNOWN_KEY} {parent}"),
                );
                self.push(problem);
            }
        }
    }

    /// The node at `key` in `parent`, or `None` when it is absent or null (a null reported).
    fn node<'tree>(&mut self, parent: &'tree Map, key: &str) -> Option<&'tree Node> {
        let node = parent.get(Self::name(key))?;
        if matches!(node.value, Raw::Null) {
            let problem = Problem::new(key, self.source(node), RULE_NULL);
            self.push(problem);
            return None;
        }
        Some(node)
    }

    /// The mapping at `key` in `parent`, its unknown keys reported.
    fn section<'tree>(
        &mut self,
        parent: &'tree Map,
        key: &str,
        known: &[&str],
    ) -> Option<&'tree Map> {
        self.section_at(parent, key, known).map(|(map, _)| map)
    }

    /// [`Self::section`] with where the mapping is.
    fn section_at<'tree>(
        &mut self,
        parent: &'tree Map,
        key: &str,
        known: &[&str],
    ) -> Option<(&'tree Map, Source)> {
        let node = self.node(parent, key)?;
        let source = self.source(node);
        self.mapping(node, key, known).map(|map| (map, source))
    }

    /// `node` as a mapping at `key`, its unknown keys reported.
    fn mapping<'tree>(
        &mut self,
        node: &'tree Node,
        key: &str,
        known: &[&str],
    ) -> Option<&'tree Map> {
        if let Raw::Map(map) = &node.value {
            self.unknown_keys(map, key, known);
            Some(map)
        } else {
            let problem = Problem::new(
                key,
                self.source(node),
                format!("expected a mapping, got {}", node.value.kind()),
            );
            self.push(problem);
            None
        }
    }

    /// The value at `key`, read by `read`.
    fn field<T>(
        &mut self,
        parent: &Map,
        key: &str,
        read: impl FnOnce(&Typing, &Node) -> Result<T, TypeError>,
    ) -> Option<Field<T>> {
        let node = self.node(parent, key)?;
        self.read(node, key, read)
    }

    fn read<T>(
        &mut self,
        node: &Node,
        key: &str,
        read: impl FnOnce(&Typing, &Node) -> Result<T, TypeError>,
    ) -> Option<Field<T>> {
        let source = self.source(node);
        match read(&self.typing, node) {
            Ok(value) => Some(Field { value, source }),
            Err(error) => {
                self.push(Problem::new(key, source, type_rule(&error)));
                None
            }
        }
    }

    /// The list `node` at `key`.
    fn list<'tree>(&mut self, node: &'tree Node, key: &str) -> Option<Field<Vec<&'tree Node>>> {
        let source = self.source(node);
        match self.typing.list(node) {
            Ok(value) => Some(Field { value, source }),
            Err(error) => {
                self.push(Problem::new(key, source, type_rule(&error)));
                None
            }
        }
    }

    /// Text at `key` parsed with `FromStr`, whose error text (which never quotes the value) is
    /// the rule.
    fn parsed<T>(&mut self, parent: &Map, key: &str) -> Option<T>
    where
        T: std::str::FromStr,
        T::Err: std::fmt::Display,
    {
        let text = self.field(parent, key, Typing::text)?;
        match text.value.parse() {
            Ok(value) => Some(value),
            Err(error) => {
                self.push(Problem::new(key, text.source, error.to_string()));
                None
            }
        }
    }

    /// A log level at `key`.
    fn level(&mut self, parent: &Map, key: &str) -> Option<Level> {
        let text = self.field(parent, key, Typing::text)?;
        match logger::parse_level(&text.value) {
            Ok(level) => Some(level),
            Err(error) => {
                self.push(Problem::new(key, text.source, error.to_string()));
                None
            }
        }
    }

    /// A secret given inline: text, wrapped at once so no draft ever prints it.
    fn secret(&mut self, parent: &Map, key: &str) -> Option<Field<Secret>> {
        self.field(parent, key, Typing::text).map(|text| Field {
            value: Secret::new(text.value),
            source: text.source,
        })
    }

    fn duration(&mut self, parent: &Map, key: &str) -> Option<Field<SignedDuration>> {
        self.field(parent, key, Typing::duration)
    }

    /// A file path: text that is not blank.
    fn path(&mut self, parent: &Map, key: &str) -> Option<Field<PathBuf>> {
        let text = self.field(parent, key, Typing::text)?;
        if text.value.trim().is_empty() {
            self.push(Problem::new(
                key,
                text.source,
                "a file path cannot be blank",
            ));
            return None;
        }
        Some(Field {
            value: PathBuf::from(text.value),
            source: text.source,
        })
    }

    /// A `labels` mapping: label names to text. The names are checked here and never quoted.
    fn labels(&mut self, parent: &Map, key: &str) -> Option<Labels> {
        let node = self.node(parent, key)?;
        let Raw::Map(map) = &node.value else {
            let problem = Problem::new(
                key,
                self.source(node),
                format!("expected a mapping, got {}", node.value.kind()),
            );
            self.push(problem);
            return None;
        };
        let mut labels = Labels::new();
        for (name, value) in map {
            if !is_label_name(name) {
                let problem = Problem::new(
                    key,
                    self.source(value),
                    "not a label name: a letter or _, then letters, digits or _",
                );
                self.push(problem);
                continue;
            }
            if matches!(value.value, Raw::Null) {
                let problem = Problem::new(key, self.source(value), "label has no value");
                self.push(problem);
                continue;
            }
            if let Some(text) = self.read(value, key, Typing::text) {
                labels.insert(name.clone(), text.value);
            }
        }
        Some(labels)
    }

    /// A `severity_from_priority` list of `{priority, severity}` entries; an entry with a problem
    /// is left out, and a priority given twice is a problem.
    fn severity_list(&mut self, parent: &Map, key: &str) -> Option<SeverityList> {
        let node = self.node(parent, key)?;
        let items = self.list(node, key)?;
        let mut entries = BTreeMap::new();
        for (index, item) in items.value.iter().enumerate() {
            let entry = format!("{key}[{index}]");
            if matches!(item.value, Raw::Null) {
                let problem = Problem::new(entry, self.source(item), RULE_NULL);
                self.push(problem);
                continue;
            }
            let Some(fields) = self.mapping(item, &entry, &SEVERITY_KEYS) else {
                continue;
            };
            let priority_key = format!("{entry}.priority");
            let severity_key = format!("{entry}.severity");
            let priority = self.required(fields, &priority_key, item, Typing::integer);
            let severity = self.required(fields, &severity_key, item, Typing::text);
            // Each field is checked on its own, so one entry reports all of its problems at once.
            let priority = priority.and_then(|priority| {
                if let Ok(value) = u64::try_from(priority.value) {
                    Some((value, priority.source))
                } else {
                    self.push(Problem::new(
                        &priority_key,
                        priority.source,
                        "a priority cannot be negative",
                    ));
                    None
                }
            });
            let severity = severity.and_then(|severity| match severity.value.parse::<Severity>() {
                Ok(value) => Some(value),
                Err(error) => {
                    self.push(Problem::new(
                        severity_key,
                        severity.source,
                        error.to_string(),
                    ));
                    None
                }
            });
            let (Some((priority_value, priority_source)), Some(severity_value)) =
                (priority, severity)
            else {
                continue;
            };
            if entries.insert(priority_value, severity_value).is_some() {
                self.push(Problem::new(
                    priority_key,
                    priority_source,
                    "this priority is already listed: give each priority once",
                ));
            }
        }
        Some(Field {
            value: entries,
            source: items.source,
        })
    }

    /// A key a mapping entry must have: a problem at the entry when it is missing.
    fn required<T>(
        &mut self,
        fields: &Map,
        key: &str,
        entry: &Node,
        read: impl FnOnce(&Typing, &Node) -> Result<T, TypeError>,
    ) -> Option<Field<T>> {
        if !fields.contains_key(Self::name(key)) {
            let problem = Problem::new(key, self.source(entry), "required");
            self.push(problem);
            return None;
        }
        self.field(fields, key, read)
    }

    fn apps(&mut self, node: &Node) -> Vec<AppDraft> {
        if matches!(node.value, Raw::Null) {
            let problem = Problem::new("apps", self.source(node), RULE_NULL);
            self.push(problem);
            return Vec::new();
        }
        let Some(items) = self.list(node, "apps") else {
            return Vec::new();
        };
        let mut apps = Vec::new();
        for (index, item) in items.value.iter().enumerate() {
            let key = format!("apps[{index}]");
            if matches!(item.value, Raw::Null) {
                let problem = Problem::new(key, self.source(item), RULE_NULL);
                self.push(problem);
                continue;
            }
            let Some(fields) = self.mapping(item, &key, &APP_KEYS) else {
                continue;
            };
            let app = AppDraft {
                index,
                source: self.source(item),
                name: self.field(fields, &format!("{key}.name"), Typing::text),
                token: self.secret(fields, &format!("{key}.token")),
                token_file: self.path(fields, &format!("{key}.token_file")),
                alertname: self
                    .field(fields, &format!("{key}.alertname"), Typing::text)
                    .map(|name| name.value),
                labels: self.labels(fields, &format!("{key}.labels")),
                severity_from_priority: self
                    .severity_list(fields, &format!("{key}.severity_from_priority")),
            };
            apps.push(app);
        }
        apps
    }
}

/// Prometheus's label name syntax: `[a-zA-Z_][a-zA-Z0-9_]*`.
fn is_label_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// A type error's rule, never quoting the value: config-layer's own texts do, and the value may
/// be a secret written under the wrong key.
fn type_rule(error: &TypeError) -> String {
    match error {
        TypeError::Expected { expected, got } => format!("expected {expected}, got {got}"),
        TypeError::NotFinite(_) => "not a finite number".to_owned(),
        TypeError::InvalidNumber(_) => "not a whole number in decimal".to_owned(),
        TypeError::TooLarge(_) => "the number is too large".to_owned(),
        TypeError::NotWhole(_) => "not a whole number".to_owned(),
        TypeError::InvalidBoolean { .. } => "not a boolean: write true or false".to_owned(),
        TypeError::Duration(_) => "not a duration such as 500ms, 10s or 2m".to_owned(),
        // TypeError is non_exhaustive; a kind added later is reported without its text.
        _ => "invalid value".to_owned(),
    }
}
