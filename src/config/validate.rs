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

//! The rules that span keys, the defaults and the secret files: a [`Draft`] into a [`Config`].

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use config_layer::{EmptySecret, SecretTrim, Source, read_secret_file};
use jiff::SignedDuration;

use super::decode::{Draft, Field, SeverityList};
use super::{
    Alertmanager, AlertmanagerUrl, App, Auth, Config, DEFAULT_ALERT_NAME, Defaults, Log, Problem,
    Secret, Server, SeverityMap, Tls,
};

const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// The default `attempt_timeout` when `timeout` is longer.
const DEFAULT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(2);

const RULE_REQUIRED: &str = "required";
const RULE_POSITIVE: &str = "must be longer than zero";

impl Draft {
    /// Applies the rules that span keys and reads the secret files.
    ///
    /// # Errors
    ///
    /// Every problem, the decoding ones included, sorted by key.
    pub fn validate(self) -> Result<Config, Vec<Problem>> {
        let mut problems = Problems(self.problems.clone());
        let server = Server {
            listen_address: self.listen_address.unwrap_or_default(),
            shutdown_timeout: problems
                .positive(self.shutdown_timeout.as_ref(), "server.shutdown_timeout")
                .unwrap_or(DEFAULT_SHUTDOWN_TIMEOUT),
        };
        let defaults_log = Log::default();
        let log = Log {
            format: self.log_format.unwrap_or(defaults_log.format),
            level: self.log_level.unwrap_or(defaults_log.level),
        };
        let alertmanager = problems.alertmanager(&self);
        let defaults = problems.defaults(&self);
        let apps = problems.apps(&self);
        match (alertmanager, defaults) {
            (Some(alertmanager), Some(defaults)) if problems.0.is_empty() => Ok(Config {
                server,
                log,
                alertmanager,
                defaults,
                apps,
            }),
            (Some(_) | None, Some(_) | None) => {
                if problems.0.is_empty() {
                    // Every rule that leaves a section unset reports why; should one ever fail
                    // to, the process still says what went wrong.
                    problems.push(
                        "the top level",
                        Source::Missing,
                        "the configuration is incomplete",
                    );
                }
                problems.0.sort_by(|left, right| left.key.cmp(&right.key));
                Err(problems.0)
            }
        }
    }
}

struct Problems(Vec<Problem>);

impl Problems {
    fn push(&mut self, key: impl Into<String>, source: Source, rule: impl Into<String>) {
        self.0.push(Problem::new(key, source, rule));
    }

    /// Reports `key` as missing with `rule`, unless a problem already names it, a key under it or
    /// its `<key>_file`: a value that was written but did not decode is not also missing.
    fn missing(&mut self, key: &str, source: Source, rule: &str) {
        let file_key = format!("{key}_file");
        let reported = self.0.iter().any(|problem| {
            problem.key == key
                || problem.key == file_key
                || problem
                    .key
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with(['.', '[']))
        });
        if !reported {
            self.push(key, source, rule);
        }
    }

    /// A duration that must be longer than zero, when it is set.
    fn positive(&mut self, field: Option<&Field<SignedDuration>>, key: &str) -> Option<Duration> {
        let field = field?;
        match Duration::try_from(field.value) {
            Ok(duration) if !duration.is_zero() => Some(duration),
            Ok(_) | Err(_) => {
                self.push(key, field.source.clone(), RULE_POSITIVE);
                None
            }
        }
    }

    fn alertmanager(&mut self, draft: &Draft) -> Option<Alertmanager> {
        let url = match &draft.url {
            None => {
                self.missing("alertmanager.url", Source::Missing, RULE_REQUIRED);
                None
            }
            Some(field) => match field.value.parse::<AlertmanagerUrl>() {
                Ok(url) => Some(url),
                Err(error) => {
                    self.push("alertmanager.url", field.source.clone(), error.to_string());
                    None
                }
            },
        };
        let timeout = if draft.timeout.is_some() {
            self.positive(draft.timeout.as_ref(), "alertmanager.timeout")
        } else {
            Some(DEFAULT_TIMEOUT)
        };
        let attempt_timeout = match &draft.attempt_timeout {
            None => timeout.map(|timeout| timeout.min(DEFAULT_ATTEMPT_TIMEOUT)),
            Some(field) => {
                let attempt = self.positive(Some(field), "alertmanager.attempt_timeout");
                match (attempt, timeout) {
                    (Some(attempt), Some(timeout)) if attempt > timeout => {
                        self.push(
                            "alertmanager.attempt_timeout",
                            field.source.clone(),
                            "must not be longer than alertmanager.timeout, which bounds the \
                             whole forward",
                        );
                        None
                    }
                    (attempt, _) => attempt,
                }
            }
        };
        let auth = self.auth(draft);
        let tls = Tls {
            ca_file: draft.ca_file.as_ref().map(|field| field.value.clone()),
            insecure_skip_verify: draft.insecure_skip_verify.unwrap_or(false),
        };
        Some(Alertmanager {
            url: url?,
            timeout: timeout?,
            attempt_timeout: attempt_timeout?,
            auth: auth?,
            tls,
        })
    }

    fn auth(&mut self, draft: &Draft) -> Option<Auth> {
        let bearer = self.secret(
            draft.bearer_token.as_ref(),
            draft
                .bearer_token_file
                .as_ref()
                .map(|field| (field, "alertmanager.bearer_token_file")),
            "alertmanager.bearer_token",
        );
        let Some(basic) = &draft.basic_auth else {
            return match bearer {
                Secretly::Absent => Some(Auth::None),
                Secretly::Present(token) => Some(Auth::Bearer(token)),
                Secretly::Failed => None,
            };
        };
        // The conflict is recorded, then the Basic fields are still checked, so every problem is
        // reported at once; conflicting credentials are refused either way.
        let conflict = !matches!(bearer, Secretly::Absent);
        if conflict {
            self.push(
                "alertmanager.basic_auth",
                basic.source.clone(),
                "alertmanager.basic_auth and alertmanager.bearer_token are mutually exclusive",
            );
        }
        let username = match &basic.username {
            Some(field) if !field.value.trim().is_empty() => Some(field.value.clone()),
            Some(field) => {
                self.push(
                    "alertmanager.basic_auth.username",
                    field.source.clone(),
                    "cannot be blank",
                );
                None
            }
            None => {
                self.missing(
                    "alertmanager.basic_auth.username",
                    basic.source.clone(),
                    RULE_REQUIRED,
                );
                None
            }
        };
        let password = match self.secret(
            basic.password.as_ref(),
            basic
                .password_file
                .as_ref()
                .map(|field| (field, "alertmanager.basic_auth.password_file")),
            "alertmanager.basic_auth.password",
        ) {
            Secretly::Present(password) => Some(password),
            Secretly::Absent => {
                self.missing(
                    "alertmanager.basic_auth.password",
                    basic.source.clone(),
                    "required: set password or password_file",
                );
                None
            }
            Secretly::Failed => None,
        };
        if conflict {
            return None;
        }
        Some(Auth::Basic {
            username: username?,
            password: password?,
        })
    }

    /// A secret given inline at `key` or in a file at `<key>_file`: at most one of them, not
    /// blank, and a file that can be read.
    fn secret(
        &mut self,
        inline: Option<&Field<Secret>>,
        file: Option<(&Field<std::path::PathBuf>, &str)>,
        key: &str,
    ) -> Secretly {
        match (inline, file) {
            (None, None) => Secretly::Absent,
            (Some(_), Some((file, file_key))) => {
                self.push(
                    file_key,
                    file.source.clone(),
                    format!("{key} and {file_key} are mutually exclusive"),
                );
                Secretly::Failed
            }
            (Some(inline), None) => {
                let text = inline.value.expose();
                if text.trim().is_empty() {
                    self.push(key, inline.source.clone(), "cannot be blank");
                    Secretly::Failed
                } else if text.trim() != text {
                    self.push(
                        key,
                        inline.source.clone(),
                        "must not start or end with white space",
                    );
                    Secretly::Failed
                } else {
                    Secretly::Present(inline.value.clone())
                }
            }
            (None, Some((file, file_key))) => self.secret_file(&file.value, file_key),
        }
    }

    fn secret_file(&mut self, path: &Path, key: &str) -> Secretly {
        match read_secret_file(key, path, SecretTrim::Whitespace, EmptySecret::Refused) {
            Ok(secret) => Secretly::Present(Secret::new(secret)),
            Err(error) => {
                let rule = match &error {
                    config_layer::SecretError::Read { source, .. } => {
                        format!("cannot read the file: {}", source.kind())
                    }
                    config_layer::SecretError::NotUtf8 { .. } => {
                        "the file is not UTF-8 text".to_owned()
                    }
                    config_layer::SecretError::Empty { .. } => "the file holds nothing".to_owned(),
                    // SecretError is non_exhaustive; a kind added later is reported without its
                    // text.
                    _ => "cannot use the file".to_owned(),
                };
                self.push(
                    key,
                    Source::SecretFile {
                        key: key.to_owned(),
                        path: path.to_owned(),
                    },
                    rule,
                );
                Secretly::Failed
            }
        }
    }

    fn defaults(&mut self, draft: &Draft) -> Option<Defaults> {
        let ttl = match &draft.ttl {
            None => {
                self.missing("defaults.ttl", Source::Missing, RULE_REQUIRED);
                None
            }
            Some(field) => self.positive(Some(field), "defaults.ttl"),
        };
        let severity_from_priority = match &draft.severity_from_priority {
            None => {
                self.missing(
                    "defaults.severity_from_priority",
                    Source::Missing,
                    RULE_REQUIRED,
                );
                None
            }
            Some(list) => {
                let map = severity_map(list);
                if map.is_none() {
                    self.push(
                        "defaults.severity_from_priority",
                        list.source.clone(),
                        "must list at least one priority",
                    );
                }
                map
            }
        };
        let alertname = draft
            .alertname
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(DEFAULT_ALERT_NAME)
            .to_owned();
        Some(Defaults {
            alertname,
            ttl: ttl?,
            labels: draft.labels.clone().unwrap_or_default(),
            severity_from_priority: severity_from_priority?,
        })
    }

    fn apps(&mut self, draft: &Draft) -> Vec<App> {
        let mut apps = Vec::new();
        // The index of the first app with each token, to name it in a duplicate's problem.
        let mut tokens: BTreeMap<String, usize> = BTreeMap::new();
        for app in &draft.apps {
            let key = format!("apps[{}]", app.index);
            let name = match &app.name {
                Some(field) if !field.value.trim().is_empty() => {
                    Some(field.value.trim().to_owned())
                }
                Some(field) => {
                    self.push(
                        format!("{key}.name"),
                        field.source.clone(),
                        "cannot be blank",
                    );
                    None
                }
                None => {
                    self.missing(&format!("{key}.name"), app.source.clone(), RULE_REQUIRED);
                    None
                }
            };
            let token_key = format!("{key}.token");
            let token_file_key = format!("{key}.token_file");
            let token = match self.secret(
                app.token.as_ref(),
                app.token_file
                    .as_ref()
                    .map(|field| (field, token_file_key.as_str())),
                &token_key,
            ) {
                Secretly::Present(token) => Some(token),
                Secretly::Absent => {
                    self.missing(
                        &token_key,
                        app.source.clone(),
                        "required: set token or token_file",
                    );
                    None
                }
                Secretly::Failed => None,
            };
            if let Some(token) = &token {
                if let Some(first) = tokens.get(token.expose()) {
                    self.push(
                        token_key.clone(),
                        app.source.clone(),
                        format!("the same token as apps[{first}]: every app needs its own token"),
                    );
                    continue;
                }
                tokens.insert(token.expose().to_owned(), app.index);
            }
            let (Some(name), Some(token)) = (name, token) else {
                continue;
            };
            apps.push(App {
                name,
                token,
                alertname: app
                    .alertname
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                labels: app.labels.clone().unwrap_or_default(),
                severity_from_priority: app.severity_from_priority.as_ref().and_then(severity_map),
            });
        }
        apps
    }
}

/// A secret's state after its keys were read.
enum Secretly {
    /// Neither key is set.
    Absent,
    /// The secret.
    Present(Secret),
    /// A problem was reported.
    Failed,
}

fn severity_map(list: &SeverityList) -> Option<SeverityMap> {
    SeverityMap::new(list.value.clone())
}
