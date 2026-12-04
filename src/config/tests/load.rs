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

//! The loader: the file, the environment over it, and the problems of both.

use std::path::Path;

use super::{MINIMAL, Scratch, problem_lines, problems};
use crate::config::{LoadError, Source, load_from};

#[test]
fn the_environment_overrides_a_scalar_beside_a_yaml_list() {
    let yaml = format!("{MINIMAL}apps:\n  - {{ name: one, token: TOKEN }}\n");
    let scratch = Scratch::new(&yaml);
    let config = scratch
        .load(&[
            ("GOTILERT_DEFAULTS__TTL", "5m"),
            ("GOTILERT_SERVER__LISTEN_ADDRESS", "127.0.0.1:9000"),
            (
                "GOTILERT_ALERTMANAGER__TLS_CONFIG__INSECURE_SKIP_VERIFY",
                "true",
            ),
        ])
        .expect("valid");
    assert_eq!(config.defaults.ttl.as_secs(), 300);
    assert_eq!(config.server.listen_address.to_string(), "127.0.0.1:9000");
    assert!(config.alertmanager.tls.insecure_skip_verify);
    assert_eq!(config.apps.len(), 1);
    assert_eq!(config.defaults.severity_from_priority.iter().count(), 3);
}

#[test]
fn labels_come_from_the_environment_with_their_case() {
    let config = Scratch::new(MINIMAL)
        .load(&[("GOTILERT_DEFAULTS__LABELS__Team", "storage")])
        .expect("valid");
    assert_eq!(config.defaults.labels["Team"], "storage");
    assert_eq!(config.defaults.labels["source"], "gotilert");
}

#[test]
fn the_environment_cannot_set_a_list() {
    let scratch = Scratch::new(MINIMAL);
    let problems = scratch
        .load(&[
            ("GOTILERT_APPS__0__TOKEN", super::SENTINEL),
            (
                "GOTILERT_DEFAULTS__SEVERITY_FROM_PRIORITY__0__PRIORITY",
                "1",
            ),
            ("GOTILERT_SERVER__UNKNOWN", super::SENTINEL),
            ("GOTILERT_NOPE__X", super::SENTINEL),
        ])
        .expect_err("problems");
    let sources: Vec<String> = problems
        .iter()
        .map(|problem| problem.source.to_string())
        .collect();
    assert_eq!(
        problem_lines(problems),
        [
            "apps: apps is read from the configuration file only: the environment cannot set a \
             list",
            "defaults.severity_from_priority: defaults.severity_from_priority is read from the \
             configuration file only: the environment cannot set a list",
            "server: unknown key under server",
            "the top level: unknown key under the top level",
        ]
    );
    assert_eq!(
        sources,
        [
            "environment variable GOTILERT_APPS__0__TOKEN",
            "environment variable GOTILERT_DEFAULTS__SEVERITY_FROM_PRIORITY__0__PRIORITY",
            "environment variable GOTILERT_SERVER__UNKNOWN",
            "environment variable GOTILERT_NOPE__X",
        ]
    );
}

#[test]
fn a_variable_without_nesting_is_ignored() {
    let scratch = Scratch::new(MINIMAL);
    let env = [("GOTILERT_VERSION".to_owned(), "v1".to_owned())];
    let draft = load_from(&scratch.config(), true, &env).expect("readable");
    assert_eq!(draft.ignored_env, ["GOTILERT_VERSION"]);
    assert!(draft.validate().is_ok());
}

#[test]
fn integer_mapping_keys_of_1x_are_refused_without_a_value() {
    // 1.x wrote severityFromPriority as a map with integer keys; config-layer refuses a mapping
    // key that is not text, so the file does not parse.
    let unquoted = MINIMAL.replace(
        "  severity_from_priority:\n    - { priority: 0, severity: info }\n    \
         - { priority: 1, severity: warning }\n    - { priority: 2, severity: critical }\n",
        "  severity_from_priority:\n    0: info\n    5: warning\n",
    );
    let scratch = Scratch::new(&unquoted);
    let error = load_from(&scratch.config(), true, &[]).expect_err("a YAML error");
    assert!(matches!(error, LoadError::Yaml { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .starts_with("invalid YAML in the configuration file "),
        "{error}"
    );

    // Quoted, the keys are text: the map is not the list the key wants.
    let quoted = unquoted.replace(
        "    0: info\n    5: warning\n",
        "    \"0\": info\n    \"5\": warning\n",
    );
    assert_eq!(
        problems(&quoted),
        ["defaults.severity_from_priority: expected a list, got a map"]
    );
}

#[test]
fn unknown_keys_and_nulls_are_reported_where_they_are() {
    let yaml =
        format!("{MINIMAL}server:\n  listen_addr: \":8008\"\n  shutdown_timeout:\nextra: 1\n");
    let scratch = Scratch::new(&yaml);
    let problems = scratch.load(&[]).expect_err("problems");
    let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
    let file = scratch.config().display().to_string();
    assert_eq!(
        lines,
        [
            format!("server: unknown key under server ({file}:12:16)"),
            format!(
                "server.shutdown_timeout: key has no value: write a value or remove the key \
                 ({file}:13:19)"
            ),
            format!("the top level: unknown key under the top level ({file}:14:8)"),
        ]
    );
}

#[test]
fn values_of_the_wrong_type_are_refused() {
    let yaml = format!("{MINIMAL}server: {{ shutdown_timeout: 10 }}\nlog: [json]\n");
    assert_eq!(
        problems(&yaml),
        [
            "log: expected a mapping, got a list",
            "server.shutdown_timeout: expected a duration as text, got a number",
        ]
    );
}

#[test]
fn a_missing_file_is_empty_at_the_default_path_and_an_error_when_given() {
    let scratch = Scratch::new("");
    let missing = scratch.path().join("missing.yaml");
    let error = load_from(&missing, true, &[]).expect_err("not found");
    assert!(matches!(error, LoadError::FileNotFound { .. }));

    let problems = load_from(&missing, false, &[])
        .expect("an empty configuration")
        .validate()
        .expect_err("required keys");
    assert_eq!(
        problem_lines(problems.clone()),
        [
            "alertmanager.url: required",
            "defaults.severity_from_priority: required",
            "defaults.ttl: required",
        ]
    );
    assert!(
        problems
            .iter()
            .all(|problem| problem.source == Source::Missing)
    );
}

#[test]
fn the_draft_keeps_the_listen_address_despite_other_problems() {
    let scratch = Scratch::new("server: { listen_address: \"127.0.0.1:9100\" }\nnonsense: 1\n");
    let draft = load_from(&scratch.config(), true, &[]).expect("readable");
    assert_eq!(
        draft
            .listen_address
            .map(|address| address.to_string())
            .as_deref(),
        Some("127.0.0.1:9100")
    );
    assert!(!draft.problems.is_empty());
}

#[test]
fn a_directory_is_not_readable() {
    let scratch = Scratch::new("");
    let error = load_from(scratch.path(), true, &[]).expect_err("a directory");
    assert!(matches!(error, LoadError::Read { .. }), "{error:?}");
    let _: &Path = scratch.path();
}
