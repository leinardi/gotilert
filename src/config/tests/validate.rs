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

//! The validation rules, the Go tests first.

use std::time::Duration;

use super::{MINIMAL, load, problems};
use crate::config::{Auth, DEFAULT_ALERT_NAME, ListenAddress, Severity};
use crate::logger::Format;

/// Go: `TestValidateDefaultsSeverityMapRequired`
#[test]
fn defaults_severity_list_is_required() {
    let yaml = MINIMAL
        .replace("  severity_from_priority:\n", "")
        .replace("    - { priority: 0, severity: info }\n", "")
        .replace("    - { priority: 1, severity: warning }\n", "")
        .replace("    - { priority: 2, severity: critical }\n", "");
    assert_eq!(
        problems(&yaml),
        ["defaults.severity_from_priority: required"]
    );
    let empty = format!("{yaml}  severity_from_priority: []\n");
    assert_eq!(
        problems(&empty),
        ["defaults.severity_from_priority: must list at least one priority"]
    );
}

/// Go: `TestValidateSetsDefaultAlertName`
#[test]
fn a_blank_default_alertname_is_the_default_one() {
    let unset = load(MINIMAL).expect("valid");
    assert_eq!(unset.defaults.alertname, DEFAULT_ALERT_NAME);
    let blank =
        load(&MINIMAL.replace("defaults:\n", "defaults:\n  alertname: \"  \"\n")).expect("valid");
    assert_eq!(blank.defaults.alertname, DEFAULT_ALERT_NAME);
}

/// Go: `TestValidateAppsAppNameRequired`
#[test]
fn an_app_name_is_required() {
    let yaml = format!("{MINIMAL}apps:\n  - token: TOKEN\n  - name: \" \"\n    token: OTHER\n");
    assert_eq!(
        problems(&yaml),
        ["apps[0].name: required", "apps[1].name: cannot be blank"]
    );
}

/// Go: `TestValidateAppsNormalizesSeverityMap`
#[test]
fn severities_are_canonicalised() {
    let yaml = format!(
        "{MINIMAL}apps:\n  - name: truenas\n    token: TOKEN\n    severity_from_priority:\n      \
         - {{ priority: 0, severity: INFO }}\n      - {{ priority: 2, severity: warn }}\n      \
         - {{ priority: 5, severity: CRIT }}\n"
    );
    let config = load(&yaml).expect("valid");
    let severities = config.apps[0]
        .severity_from_priority
        .as_ref()
        .expect("the app's list");
    assert_eq!(
        severities.iter().collect::<Vec<_>>(),
        [
            (0, Severity::Info),
            (2, Severity::Warning),
            (5, Severity::Critical)
        ]
    );
}

/// Go: `TestValidateDefaultsTTLMustBePositive`
#[test]
fn the_ttl_must_be_positive() {
    assert_eq!(
        problems(&MINIMAL.replace("ttl: 1h", "ttl: 0s")),
        ["defaults.ttl: must be longer than zero"]
    );
    assert_eq!(
        problems(&MINIMAL.replace("  ttl: 1h\n", "")),
        ["defaults.ttl: required"]
    );
}

#[test]
fn the_minimal_configuration_takes_the_defaults() {
    let config = load(MINIMAL).expect("valid");
    assert_eq!(config.server.listen_address, ListenAddress::default());
    assert_eq!(config.server.listen_address.to_string(), ":8008");
    assert_eq!(config.server.shutdown_timeout, Duration::from_secs(10));
    assert_eq!(config.log.format, Format::Text);
    assert_eq!(config.log.level, tracing::Level::INFO);
    assert_eq!(config.alertmanager.timeout, Duration::from_secs(5));
    assert_eq!(config.alertmanager.attempt_timeout, Duration::from_secs(2));
    assert_eq!(config.alertmanager.auth, Auth::None);
    assert_eq!(config.defaults.ttl, Duration::from_secs(3600));
    assert!(config.apps.is_empty());
}

#[test]
fn the_attempt_timeout_defaults_within_the_timeout() {
    let short = load(&MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        "  url: http://alertmanager.example.local\n  timeout: 1s\n",
    ))
    .expect("valid");
    assert_eq!(short.alertmanager.attempt_timeout, Duration::from_secs(1));

    let longer = MINIMAL.replace(
        "  url: http://alertmanager.example.local\n",
        "  url: http://alertmanager.example.local\n  timeout: 1s\n  attempt_timeout: 2s\n",
    );
    assert_eq!(
        problems(&longer),
        [
            "alertmanager.attempt_timeout: must not be longer than alertmanager.timeout, which \
          bounds the whole forward"
        ]
    );
    assert_eq!(
        problems(&MINIMAL.replace(
            "  url: http://alertmanager.example.local\n",
            "  url: http://alertmanager.example.local\n  timeout: 0s\n",
        )),
        ["alertmanager.timeout: must be longer than zero"]
    );
}

#[test]
fn the_url_keeps_its_base_path_and_refuses_credentials() {
    let config = load(&MINIMAL.replace(
        "http://alertmanager.example.local",
        "HTTPS://am.example:9093/prefix/",
    ))
    .expect("valid");
    assert_eq!(
        config.alertmanager.url.alerts(),
        "https://am.example:9093/prefix/api/v2/alerts"
    );
    assert_eq!(
        config.alertmanager.url.ready(),
        "https://am.example:9093/prefix/-/ready"
    );
    for url in [
        "http://am.example",
        "http://[::1]:65535",
        "https://[fd00::2]/am",
    ] {
        let config = load(&MINIMAL.replace("http://alertmanager.example.local", url)).expect(url);
        assert_eq!(config.alertmanager.url.to_string(), url);
    }

    for (url, rule) in [
        (
            "http://user:pw@am:9093",
            "the URL must not carry credentials: set alertmanager.basic_auth or alertmanager.bearer_token",
        ),
        ("ftp://am:9093", "the scheme must be http or https"),
        ("am:9093", "the scheme must be http or https"),
        (
            "http://am:9093/?x=1",
            "the URL must not carry a query or a fragment",
        ),
        (
            "http://am:9093/#x",
            "the URL must not carry a query or a fragment",
        ),
        ("http:// am", "not a URL such as http://alertmanager:9093"),
        (
            "http://am:65536",
            "the port must be a number from 1 to 65535",
        ),
        ("http://am:0", "the port must be a number from 1 to 65535"),
        ("'http://am:'", "the port must be a number from 1 to 65535"),
        (
            "http://[::1]:99999",
            "the port must be a number from 1 to 65535",
        ),
    ] {
        assert_eq!(
            problems(&MINIMAL.replace("http://alertmanager.example.local", url)),
            [format!("alertmanager.url: {rule}")],
            "{url}"
        );
    }
    assert_eq!(
        problems(&MINIMAL.replace("  url: http://alertmanager.example.local\n", "  {}\n")),
        ["alertmanager.url: required"]
    );
}

#[test]
fn listen_addresses() {
    for (text, shown) in [
        (":8008", ":8008"),
        ("127.0.0.1:9000", "127.0.0.1:9000"),
        ("[::1]:9000", "[::1]:9000"),
        ("0.0.0.0:80", "0.0.0.0:80"),
    ] {
        let address: ListenAddress = text.parse().expect(text);
        assert_eq!(address.to_string(), shown);
    }
    for text in [
        "8008",
        ":0",
        ":65536",
        "localhost:8008",
        "::1:8008",
        ":x",
        "[::1]",
        ":",
    ] {
        assert!(text.parse::<ListenAddress>().is_err(), "{text}");
    }
}

#[test]
fn credentials_are_exclusive_and_complete() {
    let with = |alertmanager: &str| {
        MINIMAL.replace(
            "  url: http://alertmanager.example.local\n",
            &format!("  url: http://alertmanager.example.local\n{alertmanager}"),
        )
    };
    let basic = load(&with("  basic_auth: { username: admin, password: pw }\n")).expect("valid");
    assert!(matches!(
        &basic.alertmanager.auth,
        Auth::Basic { username, password } if username == "admin" && password.expose() == "pw"
    ));
    let bearer = load(&with("  bearer_token: tok\n")).expect("valid");
    assert!(matches!(&bearer.alertmanager.auth, Auth::Bearer(token) if token.expose() == "tok"));

    assert_eq!(
        problems(&with(
            "  basic_auth: { username: admin, password: pw }\n  bearer_token: tok\n"
        )),
        [
            "alertmanager.basic_auth: alertmanager.basic_auth and alertmanager.bearer_token are \
          mutually exclusive"
        ]
    );
    assert_eq!(
        problems(&with(
            "  basic_auth: { username: \" \", password: pw }\n  bearer_token: tok\n"
        )),
        [
            "alertmanager.basic_auth: alertmanager.basic_auth and alertmanager.bearer_token are \
          mutually exclusive",
            "alertmanager.basic_auth.username: cannot be blank",
        ]
    );
    assert_eq!(
        problems(&with("  basic_auth: { password: pw }\n")),
        ["alertmanager.basic_auth.username: required"]
    );
    assert_eq!(
        problems(&with("  basic_auth: { username: admin }\n")),
        ["alertmanager.basic_auth.password: required: set password or password_file"]
    );
    assert_eq!(
        problems(&with(
            "  bearer_token: tok\n  bearer_token_file: /nonexistent\n"
        )),
        [
            "alertmanager.bearer_token_file: alertmanager.bearer_token and \
          alertmanager.bearer_token_file are mutually exclusive"
        ]
    );
}

#[test]
fn credentials_over_plain_http_are_flagged() {
    let http = |alertmanager: &str| {
        MINIMAL.replace(
            "  url: http://alertmanager.example.local\n",
            &format!("  url: http://alertmanager.example.local\n{alertmanager}"),
        )
    };
    let https = |alertmanager: &str| {
        MINIMAL.replace(
            "  url: http://alertmanager.example.local\n",
            &format!("  url: https://alertmanager.example.local\n{alertmanager}"),
        )
    };
    let in_clear = |yaml: &str| {
        load(yaml)
            .expect("valid")
            .alertmanager
            .sends_credentials_in_clear()
    };
    assert!(in_clear(&http("  bearer_token: tok\n")));
    assert!(in_clear(&http(
        "  basic_auth: { username: admin, password: pw }\n"
    )));
    assert!(!in_clear(&http("")));
    assert!(!in_clear(&https("  bearer_token: tok\n")));
}

#[test]
fn apps_need_a_token_of_their_own() {
    let yaml = format!(
        "{MINIMAL}apps:\n  - {{ name: one, token: TOKEN }}\n  - {{ name: two, token: TOKEN }}\n  \
         - {{ name: three }}\n  - {{ name: four, token: \" \" }}\n  - {{ name: five, token: \" x\" }}\n"
    );
    assert_eq!(
        problems(&yaml),
        [
            "apps[1].token: the same token as apps[0]: every app needs its own token",
            "apps[2].token: required: set token or token_file",
            "apps[3].token: cannot be blank",
            "apps[4].token: must not start or end with white space",
        ]
    );
}

#[test]
fn an_app_alertname_and_list_override_only_when_set() {
    let yaml = format!(
        "{MINIMAL}apps:\n  - name: plain\n    token: A\n    alertname: \" \"\n    \
         severity_from_priority: []\n  - name: own\n    token: B\n    alertname: \" Disk \"\n    \
         labels: {{ team: storage }}\n"
    );
    let config = load(&yaml).expect("valid");
    assert_eq!(config.apps[0].alertname, None);
    assert_eq!(config.apps[0].severity_from_priority, None);
    assert_eq!(config.apps[1].alertname.as_deref(), Some("Disk"));
    assert_eq!(config.apps[1].labels["team"], "storage");
}

#[test]
fn severity_entries_are_checked() {
    let yaml = MINIMAL.replace(
        "    - { priority: 2, severity: critical }\n",
        "    - { priority: 2, severity: critical }\n    - { priority: -1, severity: info }\n    \
         - { priority: 1, severity: loud }\n    - { priority: 3 }\n    - { priority: 2, severity: info }\n    \
         - { priority: -2 }\n",
    );
    assert_eq!(
        problems(&yaml),
        [
            "defaults.severity_from_priority[3].priority: a priority cannot be negative",
            "defaults.severity_from_priority[4].severity: not a severity (allowed: info, warning, \
             critical)",
            "defaults.severity_from_priority[5].severity: required",
            "defaults.severity_from_priority[6].priority: this priority is already listed: give \
             each priority once",
            "defaults.severity_from_priority[7].priority: a priority cannot be negative",
            "defaults.severity_from_priority[7].severity: required",
        ]
    );
}

#[test]
fn labels_names_are_checked() {
    let yaml = MINIMAL.replace(
        "    source: gotilert\n",
        "    source: gotilert\n    \"bad-name\": x\n    n: 1\n",
    );
    assert_eq!(
        problems(&yaml),
        [
            "defaults.labels: not a label name: a letter or _, then letters, digits or _",
            "defaults.labels: expected text, got a number",
        ]
    );
}

#[test]
fn log_settings() {
    let config = load(&format!("{MINIMAL}log: {{ format: json, level: debug }}\n")).expect("valid");
    assert_eq!(config.log.format, Format::Json);
    assert_eq!(config.log.level, tracing::Level::DEBUG);
    assert_eq!(
        problems(&format!(
            "{MINIMAL}log: {{ format: plain, level: fatal }}\n"
        )),
        [
            "log.format: unknown log format (want text or json)",
            "log.level: unknown log level (want debug, info, warn or error)",
        ]
    );
}
