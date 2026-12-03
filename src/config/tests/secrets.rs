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

//! The secrets: read from their files, and never in a problem, an error or a log line.

use super::{MINIMAL, SENTINEL, Scratch, problem_lines};
use crate::config::{Auth, effective, load_from, log_effective, report_problems};
use tracing_setup::testing::Capture;

#[test]
fn secret_files_are_read_and_trimmed() {
    let scratch = Scratch::new("");
    let token = scratch.write("token", "  app-token\n");
    let password = scratch.write("password", "pw\n");
    let yaml = MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        &format!(
            "  url: http://alertmanager.example.local\n  basic_auth:\n    username: admin\n    \
             password_file: {}\n",
            password.display()
        ),
    ) + &format!(
        "apps:\n  - name: one\n    token_file: {}\n",
        token.display()
    );
    scratch.write("config.yaml", &yaml);
    let config = scratch.load(&[]).expect("valid");
    assert_eq!(config.apps[0].token.expose(), "app-token");
    assert!(matches!(
        &config.alertmanager.auth,
        Auth::Basic { password, .. } if password.expose() == "pw"
    ));
}

#[test]
fn an_unusable_secret_file_names_its_path_only() {
    let scratch = Scratch::new("");
    let empty = scratch.write("empty", " \n");
    let missing = scratch.path().join("missing");
    let yaml = format!(
        "{MINIMAL}apps:\n  - {{ name: one, token_file: {} }}\n  - {{ name: two, token_file: {} }}\n",
        empty.display(),
        missing.display()
    );
    scratch.write("config.yaml", &yaml);
    let problems = scratch.load(&[]).expect_err("problems");
    let sources: Vec<String> = problems
        .iter()
        .map(|problem| problem.source.to_string())
        .collect();
    assert_eq!(
        problem_lines(problems),
        [
            "apps[0].token_file: the file holds nothing",
            "apps[1].token_file: cannot read the file: entity not found",
        ]
    );
    assert_eq!(
        sources,
        [
            format!("file {} named by apps[0].token_file", empty.display()),
            format!("file {} named by apps[1].token_file", missing.display()),
        ]
    );
}

/// Every way a 1.x or a misplaced secret reaches the loader: none of its problems, errors or log
/// lines holds the sentinel.
#[test]
fn no_problem_or_error_quotes_a_secret() {
    let yamls = [
        // 1.x: the tokens are the keys of the apps map.
        format!("{MINIMAL}apps:\n  {SENTINEL}:\n    appName: one\n"),
        // A token as an unknown key's value, at the top, in a section and in an app.
        format!("{MINIMAL}token: {SENTINEL}\n"),
        MINIMAL.replace("defaults:\n", &format!("defaults:\n  token: {SENTINEL}\n")),
        format!("{MINIMAL}apps:\n  - {{ name: one, token: A, secret: {SENTINEL} }}\n"),
        // A token where another type is expected.
        MINIMAL.replace("ttl: 1h", &format!("ttl: {SENTINEL}")),
        format!("{MINIMAL}log: {{ level: {SENTINEL}, format: {SENTINEL} }}\n"),
        MINIMAL.replace(
            "http://alertmanager.example.local",
            &format!("http://{SENTINEL}@am"),
        ),
        MINIMAL.replace("http://alertmanager.example.local", SENTINEL),
        format!("{MINIMAL}server: {{ listen_address: {SENTINEL} }}\n"),
        MINIMAL.replace("severity: info", &format!("severity: {SENTINEL}")),
        MINIMAL.replace("priority: 0", &format!("priority: {SENTINEL}")),
        MINIMAL.replace(
            "    source: gotilert\n",
            &format!("    {SENTINEL}-x: {SENTINEL}\n"),
        ),
        format!(
            "{MINIMAL}apps:\n  - {{ name: one, token: \" {SENTINEL}\" }}\n  - {{ name: two, token: \" {SENTINEL}\" }}\n"
        ),
        format!(
            "{MINIMAL}apps:\n  - {{ name: one, token: {SENTINEL} }}\n  - {{ name: two, token: {SENTINEL} }}\n"
        ),
    ];
    for yaml in &yamls {
        let scratch = Scratch::new(yaml);
        let problems = scratch.load(&[]).expect_err(yaml);
        assert_no_sentinel(&problems, yaml);
    }

    // A duplicated token key in a 1.x apps map: the parser's own message would quote it.
    let duplicate = format!(
        "{MINIMAL}apps:\n  {SENTINEL}:\n    appName: one\n  {SENTINEL}:\n    appName: two\n"
    );
    let scratch = Scratch::new(&duplicate);
    let error = load_from(&scratch.config(), true, &[]).expect_err("a duplicate key");
    assert!(!format!("{error} {error:?}").contains(SENTINEL), "{error}");

    // The environment: a token where no key is.
    let scratch = Scratch::new(MINIMAL);
    let problems = scratch
        .load(&[
            ("GOTILERT_APPS__0__TOKEN", SENTINEL),
            ("GOTILERT_DEFAULTS__TOKEN", SENTINEL),
            ("GOTILERT_DEFAULTS__TTL", SENTINEL),
        ])
        .expect_err("problems");
    assert_no_sentinel(&problems, "environment");
}

fn assert_no_sentinel(problems: &[crate::config::Problem], case: &str) {
    assert!(!problems.is_empty(), "{case}: want a problem");
    let shown = format!(
        "{problems:?} {}",
        problems.iter().map(ToString::to_string).collect::<String>()
    );
    assert!(!shown.contains(SENTINEL), "{case}: {shown}");
    let (stdout, stderr) = (Capture::default(), Capture::default());
    report_problems(problems, None, stdout.clone(), stderr.clone());
    let logged = stdout.text() + &stderr.text();
    assert!(!logged.is_empty(), "{case}: nothing logged");
    assert!(!logged.contains(SENTINEL), "{case}: {logged}");
}

#[test]
fn a_draft_never_prints_an_inline_secret() {
    let yaml = MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        &format!(
            "  url: http://alertmanager.example.local\n  bearer_token: {SENTINEL}b\n  \
             basic_auth: {{ username: admin, password: {SENTINEL}p }}\n"
        ),
    ) + &format!("apps:\n  - {{ name: one, token: {SENTINEL}t }}\n");
    let scratch = Scratch::new(&yaml);
    let draft = load_from(&scratch.config(), true, &[]).expect("readable");
    let shown = format!("{draft:?}");
    assert!(shown.contains("Secret(<redacted>)"), "{shown}");
    assert!(!shown.contains(SENTINEL), "{shown}");
}

#[test]
fn a_secret_file_key_that_does_not_decode_is_reported_once() {
    let yaml = MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        "  url: http://alertmanager.example.local\n  basic_auth: { username: admin, password_file: \"\" }\n",
    ) + "apps:\n  - { name: one, token_file: \"  \" }\n  - { name: two, token_file: 5 }\n";
    assert_eq!(
        super::problems(&yaml),
        [
            "alertmanager.basic_auth.password_file: a file path cannot be blank",
            "apps[0].token_file: a file path cannot be blank",
            "apps[1].token_file: expected text, got a number",
        ]
    );
}

#[test]
fn the_effective_configuration_holds_no_secret() {
    let scratch = Scratch::new("");
    let token = scratch.write("token", SENTINEL);
    let yaml = MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        &format!("  url: http://alertmanager.example.local\n  basic_auth: {{ username: admin, password: {SENTINEL} }}\n"),
    ) + &format!(
        "apps:\n  - {{ name: one, token: {SENTINEL}x }}\n  - {{ name: two, token_file: {} }}\n",
        token.display()
    );
    scratch.write("config.yaml", &yaml);
    let config = scratch.load(&[]).expect("valid");
    assert!(!format!("{config:?} {:?}", effective(&config)).contains(SENTINEL));

    let capture = Capture::default();
    let dispatch = crate::logger::to_writer(
        capture.clone(),
        crate::logger::Format::Json,
        tracing::Level::DEBUG,
    );
    tracing::dispatcher::with_default(&dispatch, || log_effective(&config));
    let logged = capture.text();
    assert!(logged.contains("\"apps\":\"[one two]\""), "{logged}");
    assert!(
        logged.contains("\"alertmanager_auth\":\"basic\""),
        "{logged}"
    );
    assert!(!logged.contains(SENTINEL), "{logged}");
}

#[test]
fn problems_go_to_stdout_unless_the_log_settings_are_in_doubt() {
    let scratch = Scratch::new(&format!("{MINIMAL}log: {{ format: json }}\nextra: 1\n"));
    let draft = load_from(&scratch.config(), true, &[]).expect("readable");
    let settings = draft.log();
    let problems = draft.validate().expect_err("problems");
    let (stdout, stderr) = (Capture::default(), Capture::default());
    report_problems(&problems, settings, stdout.clone(), stderr.clone());
    assert!(stderr.text().is_empty());
    let lines = stdout.json_lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["key"], "the top level");
    assert_eq!(lines[0]["rule"], "unknown key under the top level");
    assert_eq!(lines[0]["message"], "invalid configuration");

    let scratch = Scratch::new(&format!("{MINIMAL}log: {{ format: xml }}\n"));
    let draft = load_from(&scratch.config(), true, &[]).expect("readable");
    let settings = draft.log();
    assert_eq!(settings, None);
    let problems = draft.validate().expect_err("problems");
    let (stdout, stderr) = (Capture::default(), Capture::default());
    report_problems(&problems, settings, stdout.clone(), stderr.clone());
    assert!(stdout.text().is_empty());
    assert!(stderr.text().contains("log.format"), "{}", stderr.text());
}
