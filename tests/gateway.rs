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

//! The binary end to end: `gotilert --config <file>` against the in-process fake Alertmanager,
//! over real sockets. JSON and form messages, the token precedence, a retried 503, the base path,
//! the shutdown and the healthcheck; then the exit codes of a refused configuration (1) and a
//! refused command line (2).

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::Instant;

#[cfg(test)]
#[path = "../src/test_support/fake_alertmanager.rs"]
#[expect(
    dead_code,
    reason = "the black-box tests use part of the unit tests' fake"
)]
mod fake_alertmanager;

use fake_alertmanager::{FakeAlertmanager, Reply};

/// How long the binary may take to start, or to stop.
const WAIT: Duration = Duration::from_secs(10);

const SENTINEL: &str = "s3cr3t-sentinel";

/// The binary, with an environment that holds only `env`.
#[expect(
    clippy::disallowed_methods,
    reason = "the black-box tests run the built gateway as a child"
)]
fn gotilert(args: &[&str], env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gotilert"));
    command
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .stdin(Stdio::null());
    command
}

fn output(args: &[&str], env: &[(&str, &str)]) -> Output {
    gotilert(args, env)
        .output()
        .unwrap_or_else(|error| panic!("run gotilert: {error}"))
}

/// A port nothing listens on, for now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map_or_else(
            |error| panic!("a free port: {error}"),
            |address| address.port(),
        )
}

/// A configuration on `port` forwarding to `url`, with three apps (one per token source) and
/// one whose token is the sentinel; the Alertmanager credentials are the sentinel too.
fn config(port: u16, url: &str) -> String {
    format!(
        r"server:
  listen_address: 127.0.0.1:{port}
  shutdown_timeout: 2s
alertmanager:
  url: {url}
  timeout: 3s
  bearer_token: {SENTINEL}-bearer
defaults:
  ttl: 5m
  labels:
    source: gotilert
  severity_from_priority:
    - {{priority: 0, severity: info}}
    - {{priority: 5, severity: warning}}
    - {{priority: 8, severity: critical}}
apps:
  - {{name: header-app, token: HEADER}}
  - {{name: query-app, token: QUERY}}
  - {{name: bearer-app, token: BEARER}}
  - {{name: secret-app, token: {SENTINEL}}}
"
    )
}

fn write_config(directory: &Path, text: &str) -> PathBuf {
    let path = directory.join("config.yaml");
    #[expect(
        clippy::disallowed_methods,
        reason = "the test writes the configuration the binary reads"
    )]
    std::fs::write(&path, text).unwrap_or_else(|error| panic!("write the config: {error}"));
    path
}

/// A running gateway, killed on drop.
struct Running {
    child: Child,
    port: u16,
    config: PathBuf,
    _directory: tempfile::TempDir,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts the gateway with `config(port, url)` and waits for its `/healthz`.
async fn start(url: &str) -> Running {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("a directory: {error}"));
    let port = free_port();
    let config = write_config(directory.path(), &config(port, url));
    let config_arg = config.to_string_lossy().into_owned();
    let child = gotilert(&["--config", &config_arg], &[])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("spawn gotilert: {error}"));
    let mut running = Running {
        child,
        port,
        config,
        _directory: directory,
    };
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok((200, _)) = running.send(&get("/healthz")).await {
            return running;
        }
        if let Ok(Some(status)) = running.child.try_wait() {
            panic!(
                "gotilert exited at startup with {status}: {}",
                running.logs()
            );
        }
        assert!(Instant::now() < deadline, "gotilert never became healthy");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

impl Running {
    /// Sends a raw request and returns the status and the body.
    async fn send(&self, request: &str) -> std::io::Result<(u16, String)> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await?;
        stream.write_all(request.as_bytes()).await?;
        let mut answer = Vec::new();
        tokio::time::timeout(WAIT, stream.read_to_end(&mut answer))
            .await
            .map_err(|_| std::io::Error::other("no answer"))??;
        let answer = String::from_utf8_lossy(&answer);
        let status = answer
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_default();
        let body = answer
            .split_once("\r\n\r\n")
            .map_or("", |(_, body)| body)
            .to_owned();
        Ok((status, body))
    }

    async fn answer(&self, request: &str) -> (u16, String) {
        self.send(request)
            .await
            .unwrap_or_else(|error| panic!("{request:?}: {error}"))
    }

    /// Sends SIGTERM and waits for the exit; returns its status and everything logged.
    async fn stop(&mut self) -> (Option<ExitStatus>, String) {
        #[expect(clippy::disallowed_methods, reason = "the test signals the gateway")]
        let signalled = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap_or_else(|error| panic!("kill: {error}"));
        assert!(signalled.success(), "kill -TERM");
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                break Some(status);
            }
            if Instant::now() > deadline {
                break None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        (status, self.logs())
    }

    /// What the gateway wrote so far, once it exited or was killed.
    fn logs(&mut self) -> String {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let mut logs = String::new();
        if let Some(mut stdout) = self.child.stdout.take() {
            let _ = stdout.read_to_string(&mut logs);
        }
        if let Some(mut stderr) = self.child.stderr.take() {
            let _ = stderr.read_to_string(&mut logs);
        }
        logs
    }
}

fn get(target: &str) -> String {
    format!("GET {target} HTTP/1.1\r\nHost: gotilert\r\nConnection: close\r\n\r\n")
}

fn post(target: &str, headers: &[(&str, &str)], body: &str) -> String {
    let headers = headers
        .iter()
        .fold(String::new(), |mut text, (name, value)| {
            let _ = write!(text, "{name}: {value}\r\n");
            text
        });
    format!(
        "POST {target} HTTP/1.1\r\nHost: gotilert\r\nConnection: close\r\n\
         Content-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
}

const JSON: (&str, &str) = ("Content-Type", "application/json");

/// The first alert of every `/api/v2/alerts` request the fake received.
fn alerts(fake: &FakeAlertmanager) -> Vec<serde_json::Value> {
    fake.requests()
        .iter()
        .filter(|request| request.path.ends_with("/api/v2/alerts"))
        .map(|request| {
            let alerts: serde_json::Value = serde_json::from_slice(&request.body)
                .unwrap_or_else(|error| panic!("the alerts: {error}"));
            alerts[0].clone()
        })
        .collect()
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or_else(|error| panic!("{body:?}: {error}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_json_message_becomes_an_alert() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let gateway = start(&fake.url()).await;
    let body = r#"{"message":"pool degraded","title":"ZFS","priority":8,"extras":{"client::notification":{"click":{"url":"https://nas"}}}}"#;
    let (status, answer) = gateway
        .answer(&post("/message", &[("X-Gotify-Key", "HEADER"), JSON], body))
        .await;
    assert_eq!(status, 200, "{answer}");
    let answer = json(&answer);
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["message"], "pool degraded");
    assert_eq!(answer["title"], "ZFS");
    let alerts = alerts(&fake);
    assert_eq!(alerts.len(), 1);
    let alert = &alerts[0];
    assert_eq!(alert["labels"]["alertname"], "GotilertNotification");
    assert_eq!(alert["labels"]["app"], "header-app");
    assert_eq!(alert["labels"]["severity"], "critical");
    assert_eq!(alert["labels"]["priority"], "8");
    assert_eq!(alert["labels"]["source"], "gotilert");
    assert_eq!(alert["labels"]["gotilert_id"], "1");
    assert_eq!(alert["annotations"]["summary"], "ZFS");
    assert_eq!(alert["annotations"]["description"], "pool degraded");
    assert_eq!(alert["annotations"]["gotify_click_url"], "https://nas");
    assert_eq!(alert["startsAt"], answer["date"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_form_message_becomes_an_alert() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let gateway = start(&fake.url()).await;
    // No Content-Type: a form, as Gotify's clients send it.
    let (status, answer) = gateway
        .answer(&post(
            "/message?token=QUERY",
            &[],
            "message=backup+done&title=Backup&priority=2",
        ))
        .await;
    assert_eq!(status, 200, "{answer}");
    let alerts = alerts(&fake);
    assert_eq!(alerts[0]["labels"]["app"], "query-app");
    assert_eq!(alerts[0]["labels"]["severity"], "info");
    assert_eq!(alerts[0]["annotations"]["description"], "backup done");
    assert_eq!(alerts[0]["annotations"]["summary"], "Backup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_token_precedence_holds() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let gateway = start(&fake.url()).await;
    let hello = r#"{"message":"hello"}"#;
    let cases = [
        (
            "/message?token=QUERY",
            vec![
                ("X-Gotify-Key", "HEADER"),
                ("Authorization", "Bearer BEARER"),
            ],
            200,
        ),
        (
            "/message?token=QUERY",
            vec![("Authorization", "Bearer BEARER")],
            200,
        ),
        ("/message", vec![("Authorization", "bearer BEARER")], 200),
        ("/message?token=QUERY", vec![("X-Gotify-Key", "WRONG")], 403),
        ("/message", vec![], 403),
    ];
    for (target, mut headers, want) in cases {
        headers.push(JSON);
        let (status, answer) = gateway.answer(&post(target, &headers, hello)).await;
        assert_eq!(status, want, "{target} {headers:?}: {answer}");
    }
    let apps: Vec<serde_json::Value> = alerts(&fake)
        .iter()
        .map(|alert| alert["labels"]["app"].clone())
        .collect();
    assert_eq!(apps, ["header-app", "query-app", "bearer-app"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_503_is_retried() {
    let fake = FakeAlertmanager::start(
        vec![Reply::status("503 Service Unavailable")],
        Reply::status("200 OK"),
    )
    .await;
    let gateway = start(&fake.url()).await;
    let (status, answer) = gateway
        .answer(&post(
            "/message",
            &[("X-Gotify-Key", "HEADER"), JSON],
            r#"{"message":"hello"}"#,
        ))
        .await;
    assert_eq!(status, 200, "{answer}");
    let alerts = alerts(&fake);
    assert_eq!(alerts.len(), 2);
    assert_eq!(
        alerts[0]["labels"]["gotilert_id"],
        alerts[1]["labels"]["gotilert_id"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_base_path_is_kept() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let gateway = start(&format!("{}/alertmanager", fake.url())).await;
    let (status, _) = gateway
        .answer(&post(
            "/message",
            &[("X-Gotify-Key", "HEADER"), JSON],
            r#"{"message":"hello"}"#,
        ))
        .await;
    assert_eq!(status, 200);
    let (status, body) = gateway.answer(&get("/readyz")).await;
    assert_eq!((status, body.as_str()), (200, "ok\n"));
    let paths: Vec<String> = fake
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .collect();
    assert_eq!(
        paths,
        ["/alertmanager/api/v2/alerts", "/alertmanager/-/ready"]
    );
}

/// SIGTERM drains and exits 0; nothing logged from start to stop holds a token or a credential.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sigterm_shuts_down_cleanly_and_nothing_secret_is_logged() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let mut gateway = start(&fake.url()).await;
    let (status, _) = gateway
        .answer(&post(
            &format!("/message?token={SENTINEL}"),
            &[JSON],
            r#"{"message":"hello"}"#,
        ))
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        fake.requests()[0].header("authorization"),
        Some(format!("Bearer {SENTINEL}-bearer").as_str())
    );
    let (exit, logs) = gateway.stop().await;
    assert_eq!(exit.and_then(|status| status.code()), Some(0), "{logs}");
    for expected in [
        "gotilert starting",
        "configuration",
        "listening",
        "http request",
        "shutdown requested",
        "shutdown complete",
    ] {
        assert!(logs.contains(expected), "{expected}: {logs}");
    }
    assert!(!logs.contains(SENTINEL), "{logs}");
}

/// A forward still hanging at SIGTERM is cut at `server.shutdown_timeout` (2 s here), before
/// `alertmanager.timeout` (3 s) would end it, and the exit is still 0.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_shutdown_is_bounded_by_its_timeout() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::Hang).await;
    let mut gateway = start(&fake.url()).await;
    let port = gateway.port;
    let in_flight = tokio::spawn(async move {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        let request = post(
            "/message",
            &[("X-Gotify-Key", "HEADER"), JSON],
            r#"{"message":"hello"}"#,
        );
        stream.write_all(request.as_bytes()).await?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.map(|_| answer)
    });
    let deadline = Instant::now() + WAIT;
    while fake.requests().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the forward never reached the fake"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let start = Instant::now();
    let (exit, logs) = gateway.stop().await;
    let elapsed = start.elapsed();
    assert_eq!(exit.and_then(|status| status.code()), Some(0), "{logs}");
    assert!(elapsed >= Duration::from_millis(1900), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(3500), "{elapsed:?}");
    assert!(logs.contains("server.shutdown_timeout passed"), "{logs}");
    let _ = in_flight.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_healthcheck_probes_the_running_gateway() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let mut gateway = start(&fake.url()).await;
    let config = gateway.config.to_string_lossy().into_owned();
    let probe = gotilert(&["--healthcheck", "--config", &config], &[]);
    let healthy = tokio::task::spawn_blocking(move || {
        let mut probe = probe;
        probe.output()
    })
    .await
    .unwrap_or_else(|error| panic!("{error}"))
    .unwrap_or_else(|error| panic!("run the probe: {error}"));
    assert_eq!(healthy.status.code(), Some(0), "{healthy:?}");
    let (exit, _) = gateway.stop().await;
    assert_eq!(exit.and_then(|status| status.code()), Some(0));
    let unhealthy = output(&["--healthcheck", "--config", &config], &[]);
    assert_eq!(unhealthy.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&unhealthy.stdout).starts_with("healthcheck: Get "),
        "{unhealthy:?}"
    );
}

/// A startup case: the arguments, the environment, and a text the output must hold.
type Case<'text> = (
    &'text [&'text str],
    &'text [(&'text str, &'text str)],
    &'text str,
);

/// Each startup failure exits 1 with its reason.
#[test]
fn configuration_problems_exit_1() {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("a directory: {error}"));
    let incomplete = write_config(directory.path(), "server:\n  listen_address: 127.0.0.1:1\n");
    let incomplete = incomplete.to_string_lossy().into_owned();
    let missing = directory.path().join("missing.yaml");
    let missing = missing.to_string_lossy().into_owned();
    let cases: [Case<'_>; 4] = [
        (&["--config", &incomplete], &[], "invalid configuration"),
        (&["--config", &missing], &[], "configuration file not found"),
        (
            &["--config", &incomplete],
            &[("GOTILERT_SERVER__SHUTDOWN_TIMEOUT", "soon")],
            "server.shutdown_timeout",
        ),
        (
            &["--config", &incomplete],
            &[("GOTILERT_APPS__0__TOKEN", SENTINEL)],
            "apps",
        ),
    ];
    for (args, env, expected) in cases {
        let result = output(args, env);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.status.code(), Some(1), "{args:?} {env:?}: {text}");
        assert!(text.contains(expected), "{args:?} {env:?}: {text}");
        assert!(!text.contains(SENTINEL), "{text}");
    }
}

/// A port already taken is a startup failure too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_address_in_use_exits_1() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap_or_else(|error| panic!("a port: {error}"));
    let port = taken
        .local_addr()
        .unwrap_or_else(|error| panic!("{error}"))
        .port();
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("a directory: {error}"));
    let config = write_config(directory.path(), &config(port, &fake.url()));
    let config = config.to_string_lossy().into_owned();
    let result = tokio::task::spawn_blocking(move || output(&["--config", &config], &[]))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let logs = String::from_utf8_lossy(&result.stdout);
    assert_eq!(result.status.code(), Some(1), "{logs}");
    assert!(logs.contains("cannot listen on 127.0.0.1:"), "{logs}");
    drop(taken);
}

/// A refused command line exits 2 before anything is read.
#[test]
fn refused_command_lines_exit_2() {
    for (args, expected) in [
        (
            &["--config.file", "x.yaml"][..],
            "'--config.file' was renamed",
        ),
        (&["-config", "x.yaml"][..], "use '--config'"),
        (&["--version"][..], "'--version' was removed"),
        (&["--log-level", "debug"][..], "'--log-level' was removed"),
        (&["extra"][..], "unexpected argument 'extra'"),
    ] {
        let result = output(args, &[]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        assert!(result.stdout.is_empty(), "{args:?}");
    }
    let help = output(&["--help"], &[]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--healthcheck"));
}
