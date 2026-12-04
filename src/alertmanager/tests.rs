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

//! The client against the in-process fake: the ported Go tests first, then the budget, the
//! stalled bodies, TLS and the secrets.

use std::path::PathBuf;
use std::time::Duration;

use http::StatusCode;
use tokio::time::Instant;

use super::retry::backoff;
use super::{Client, ForwardError};
use crate::alert::Alert;
use crate::config::{Alertmanager, Auth, Secret, Tls};
use crate::test_support::fake_alertmanager::{FakeAlertmanager, Reply};
use crate::test_support::tls::certificates;

const SENTINEL: &str = "s3cr3t-sentinel";

fn settings(url: &str, timeout: Duration, attempt_timeout: Duration) -> Alertmanager {
    Alertmanager {
        url: url.parse().expect("a valid URL"),
        timeout,
        attempt_timeout,
        auth: Auth::None,
        tls: Tls::default(),
    }
}

fn client(settings: &Alertmanager) -> Client {
    Client::new(settings).expect("a client")
}

/// A client whose system store holds one unrelated CA, so a TLS test does not depend on the
/// host's store.
fn hermetic(settings: &Alertmanager) -> Client {
    let unrelated = rustls::pki_types::CertificateDer::from(certificates().ca_der);
    Client::with_native_roots(settings, vec![unrelated]).expect("a client")
}

fn alerts() -> Vec<Alert> {
    vec![Alert {
        labels: [("alertname".to_owned(), "Test".to_owned())].into(),
        annotations: std::collections::BTreeMap::new(),
        starts_at: jiff::Timestamp::UNIX_EPOCH,
        ends_at: jiff::Timestamp::UNIX_EPOCH,
    }]
}

const SECONDS_2: Duration = Duration::from_secs(2);
const SECONDS_5: Duration = Duration::from_secs(5);

/// Go: `TestPostAlertsRetriesOn500AndEventuallySucceeds`
#[tokio::test]
async fn a_500_is_retried_until_it_succeeds() {
    let fake = FakeAlertmanager::start(
        vec![
            Reply::with_body("500 Internal Server Error", "boom\n"),
            Reply::with_body("500 Internal Server Error", "boom\n"),
        ],
        Reply::status("200 OK"),
    )
    .await;
    let client = client(&settings(&fake.url(), SECONDS_5, SECONDS_2));
    client.post_alerts(&alerts()).await.expect("a success");
    let requests = fake.requests();
    assert_eq!(requests.len(), 3);
    assert!(
        requests
            .iter()
            .all(|request| request.method == "POST" && request.path == "/api/v2/alerts")
    );
    assert_eq!(requests[0].header("content-type"), Some("application/json"));
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).expect("JSON");
    assert_eq!(body[0]["labels"]["alertname"], "Test");
}

/// Go: `TestPostAlertsRetriesAfterAttemptTimeout`. On the real clock: the fake's sockets are
/// real, and a paused clock jumps to the next timer whenever their I/O is not ready yet.
#[tokio::test]
async fn a_timed_out_attempt_is_retried_within_the_budget() {
    let fake = FakeAlertmanager::start(vec![Reply::Hang], Reply::status("200 OK")).await;
    let attempt = Duration::from_millis(300);
    let client = client(&settings(&fake.url(), SECONDS_5, attempt));
    let start = Instant::now();
    client
        .post_alerts(&alerts())
        .await
        .expect("a success after the timed-out attempt");
    let elapsed = start.elapsed();
    assert_eq!(fake.requests().len(), 2);
    assert!(elapsed >= attempt + backoff(1), "{elapsed:?}");
    assert!(elapsed < SECONDS_5, "{elapsed:?}");
}

/// Go: `TestPostAlertsDoesNotRetryOn400`
#[tokio::test]
async fn a_400_is_not_retried() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::with_body("400 Bad Request", "bad request\n"),
    )
    .await;
    let error = client(&settings(&fake.url(), SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert_eq!(error.status(), Some(StatusCode::BAD_REQUEST));
    assert!(!error.is_retryable());
    assert_eq!(fake.requests().len(), 1);
}

/// Go: `TestClientBasicAuthAppliedToReadyAndPostAlerts`
#[tokio::test]
async fn basic_credentials_go_to_both_endpoints() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let mut settings = settings(&format!("{}/prefix/", fake.url()), SECONDS_5, SECONDS_2);
    settings.auth = Auth::Basic {
        username: "user".to_owned(),
        password: Secret::new("pass"),
    };
    let client = client(&settings);
    client.ready().await.expect("ready");
    client.post_alerts(&alerts()).await.expect("a success");
    let requests = fake.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| (request.method.as_str(), request.path.as_str()))
            .collect::<Vec<_>>(),
        [
            ("GET", "/prefix/-/ready"),
            ("POST", "/prefix/api/v2/alerts")
        ]
    );
    for request in &requests {
        assert_eq!(request.header("authorization"), Some("Basic dXNlcjpwYXNz"));
    }
}

/// Go: `TestClientUnauthorizedReturnsStatusErrorWithBody`. The status is kept; the body is not,
/// since an upstream may echo the request's credentials in it.
#[tokio::test]
async fn a_401_is_a_status_failure_without_the_body() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::Complete {
            status_line: "401 Unauthorized".to_owned(),
            headers: vec![(
                "WWW-Authenticate".to_owned(),
                "Basic realm=\"alertmanager\"".to_owned(),
            )],
            body: b"unauthorized\n".to_vec(),
        },
    )
    .await;
    let error = client(&settings(&fake.url(), SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert_eq!(error.status(), Some(StatusCode::UNAUTHORIZED));
    assert_eq!(error.to_string(), "Alertmanager answered 401 Unauthorized");
    assert_eq!(fake.requests().len(), 1);
}

/// Go: `TestShouldRetryContextCanceledFalse`. A forward dropped by its caller sends nothing more.
#[tokio::test]
async fn a_dropped_forward_sends_nothing_more() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("503 Service Unavailable")).await;
    let client = client(&settings(&fake.url(), SECONDS_5, SECONDS_2));
    let forward = tokio::spawn(async move { client.post_alerts(&alerts()).await });
    // The first attempt fails at once; the forward is dropped while it waits out its backoff.
    while fake.requests().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    forward.abort();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.requests().len(), 1);
}

/// Go: `TestShouldRetryContextDeadlineExceededFalse`. The end of the budget is final, and comes
/// at `timeout`, not later. On the real clock, as the timed-out-attempt test: a paused clock
/// jumps to the next timer while the fake's socket I/O is still pending. With 200ms attempts and
/// a 1.1s budget, the third attempt starts at 1s and the budget, not the attempt, ends it.
#[tokio::test]
async fn an_upstream_that_always_hangs_fails_at_the_timeout() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::Hang).await;
    let budget = Duration::from_millis(1100);
    let client = client(&settings(&fake.url(), budget, Duration::from_millis(200)));
    let start = Instant::now();
    let error = client.post_alerts(&alerts()).await.expect_err("a failure");
    let elapsed = start.elapsed();
    assert!(!ForwardError::Timeout(budget).is_retryable());
    assert!(
        matches!(
            error,
            ForwardError::Timeout(_) | ForwardError::AttemptTimeout(_)
        ),
        "{error:?}"
    );
    assert!(elapsed >= budget, "{elapsed:?}");
    assert!(elapsed < budget + Duration::from_millis(500), "{elapsed:?}");
    let requests = fake.requests().len();
    assert!((1..=3).contains(&requests), "{requests}");
}

/// Go: `TestShouldRetryTimeoutTrue`
#[test]
fn a_timed_out_attempt_is_retryable() {
    assert!(ForwardError::AttemptTimeout(SECONDS_2).is_retryable());
    assert!(ForwardError::Status(StatusCode::TOO_MANY_REQUESTS).is_retryable());
    assert!(ForwardError::Status(StatusCode::BAD_GATEWAY).is_retryable());
    assert!(!ForwardError::Status(StatusCode::NOT_FOUND).is_retryable());
}

/// Go: `TestShouldRetryOpErrorTrue`
#[tokio::test]
async fn a_refused_connection_is_retryable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    drop(listener);
    let error = client(&settings(
        &format!("http://{address}"),
        SECONDS_5,
        SECONDS_2,
    ))
    .post_alerts(&alerts())
    .await
    .expect_err("a failure");
    assert!(matches!(error, ForwardError::Transport(_)), "{error:?}");
    assert!(error.is_retryable());
}

/// Go: `TestShouldRetryX509UnknownAuthorityFalse`
#[tokio::test]
async fn an_untrusted_certificate_is_not_retried() {
    let certificates = certificates();
    let fake =
        FakeAlertmanager::start_tls(Vec::new(), Reply::status("200 OK"), certificates.acceptor)
            .await;
    let error = hermetic(&settings(&fake.https_url(), SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert!(matches!(error, ForwardError::Tls(_)), "{error:?}");
    assert!(!error.is_retryable());
    assert_eq!(fake.connections(), 1);
    assert!(fake.requests().is_empty());
}

/// Go: `TestShouldRetryTLSRecordHeaderFalse`
#[tokio::test]
async fn https_against_a_plain_server_is_not_retried() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let url = fake.url().replace("http://", "https://");
    let error = hermetic(&settings(&url, SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert!(matches!(error, ForwardError::Tls(_)), "{error:?}");
    assert_eq!(fake.connections(), 1);
}

#[tokio::test]
async fn a_certificate_from_the_ca_file_is_trusted() {
    let certificates = certificates();
    let dir = tempfile::tempdir().expect("a temporary directory");
    let ca_file = write(&dir, "ca.pem", &certificates.ca_pem);
    let fake =
        FakeAlertmanager::start_tls(Vec::new(), Reply::status("200 OK"), certificates.acceptor)
            .await;
    let mut settings = settings(&fake.https_url(), SECONDS_5, SECONDS_2);
    settings.tls.ca_file = Some(ca_file);
    hermetic(&settings)
        .post_alerts(&alerts())
        .await
        .expect("a success");
    assert_eq!(fake.requests().len(), 1);
}

/// The system's roots are trusted: a certificate from a CA in the native store passes with no
/// `ca_file`, and fails once the store is empty.
#[tokio::test]
async fn a_certificate_from_the_system_store_is_trusted() {
    let certificates = certificates();
    let native = vec![rustls::pki_types::CertificateDer::from(
        certificates.ca_der.clone(),
    )];
    let fake =
        FakeAlertmanager::start_tls(Vec::new(), Reply::status("200 OK"), certificates.acceptor)
            .await;
    let settings = settings(&fake.https_url(), SECONDS_5, SECONDS_2);
    Client::with_native_roots(&settings, native)
        .expect("a client")
        .post_alerts(&alerts())
        .await
        .expect("a success");
    assert_eq!(fake.requests().len(), 1);
    let other = super::super::test_support::tls::certificates();
    let untrusted = vec![rustls::pki_types::CertificateDer::from(other.ca_der)];
    let error = Client::with_native_roots(&settings, untrusted)
        .expect("a client")
        .post_alerts(&alerts())
        .await
        .expect_err("another CA's certificate");
    assert!(matches!(error, ForwardError::Tls(_)), "{error:?}");
}

#[test]
fn https_with_no_trusted_certificate_is_refused() {
    let settings = settings("https://127.0.0.1:1", SECONDS_5, SECONDS_2);
    let error = Client::with_native_roots(&settings, Vec::new()).expect_err("no roots");
    assert!(matches!(error, super::BuildError::NoRoots), "{error:?}");
    // Plain HTTP needs no roots, and insecure_skip_verify trusts none.
    Client::with_native_roots(
        &self::settings("http://127.0.0.1:1", SECONDS_5, SECONDS_2),
        Vec::new(),
    )
    .expect("a plain client");
    let mut insecure = settings;
    insecure.tls.insecure_skip_verify = true;
    Client::with_native_roots(&insecure, Vec::new()).expect("an insecure client");
}

/// A retry starts only when the budget left exceeds its backoff: with 300ms of budget, the
/// second 503 comes at 200ms and its 400ms backoff does not fit, so the forward fails at once with
/// the status rather than waiting for the deadline.
#[tokio::test]
async fn a_backoff_that_does_not_fit_the_budget_ends_the_forward() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("503 Service Unavailable")).await;
    let budget = Duration::from_millis(300);
    let start = Instant::now();
    let error = client(&settings(&fake.url(), budget, budget))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert_eq!(
        error.status(),
        Some(StatusCode::SERVICE_UNAVAILABLE),
        "{error:?}"
    );
    assert_eq!(fake.requests().len(), 2);
    assert!(start.elapsed() < budget, "{:?}", start.elapsed());
}

#[tokio::test]
async fn insecure_skip_verify_accepts_an_untrusted_certificate() {
    let certificates = certificates();
    let fake =
        FakeAlertmanager::start_tls(Vec::new(), Reply::status("200 OK"), certificates.acceptor)
            .await;
    let mut settings = settings(&fake.https_url(), SECONDS_5, SECONDS_2);
    settings.tls.insecure_skip_verify = true;
    hermetic(&settings)
        .post_alerts(&alerts())
        .await
        .expect("a success");
}

#[test]
fn a_ca_file_without_certificates_is_refused() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let mut settings = settings("https://127.0.0.1:1", SECONDS_5, SECONDS_2);
    settings.tls.ca_file = Some(write(&dir, "empty.pem", "not a certificate\n"));
    let error = Client::new(&settings).expect_err("refused");
    assert!(
        error.to_string().contains("holds no PEM certificate"),
        "{error}"
    );
    settings.tls.ca_file = Some(dir.path().join("missing.pem"));
    assert!(Client::new(&settings).is_err());
    // Not verifying the chain does not make a broken ca_file acceptable.
    settings.tls.insecure_skip_verify = true;
    assert!(Client::new(&settings).is_err());
    settings.tls.ca_file = Some(write(&dir, "empty.pem", "not a certificate\n"));
    let error = Client::new(&settings).expect_err("refused");
    assert!(
        error.to_string().contains("holds no PEM certificate"),
        "{error}"
    );
}

/// A 200 whose body never finishes is a success at once, posted once: the body is never read,
/// so it cannot turn into a timeout and a retry that duplicates the alert.
#[tokio::test]
async fn a_success_with_a_stalled_body_is_prompt() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::StallBody {
            status_line: "200 OK".to_owned(),
        },
    )
    .await;
    let start = Instant::now();
    client(&settings(&fake.url(), SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect("a success");
    assert!(start.elapsed() < SECONDS_2);
    assert_eq!(fake.requests().len(), 1);
}

/// A 401 whose body never finishes is a prompt failure, posted once: it does not become a
/// retryable timeout.
#[tokio::test]
async fn a_failure_with_a_stalled_body_is_prompt() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::StallBody {
            status_line: "401 Unauthorized".to_owned(),
        },
    )
    .await;
    let start = Instant::now();
    let error = client(&settings(&fake.url(), SECONDS_5, SECONDS_2))
        .post_alerts(&alerts())
        .await
        .expect_err("a failure");
    assert!(start.elapsed() < SECONDS_2);
    assert_eq!(error.status(), Some(StatusCode::UNAUTHORIZED));
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn bearer_credentials_are_sent() {
    let fake = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let mut settings = settings(&fake.url(), SECONDS_5, SECONDS_2);
    settings.auth = Auth::Bearer(Secret::new("tok"));
    client(&settings)
        .post_alerts(&alerts())
        .await
        .expect("a success");
    assert_eq!(
        fake.requests()[0].header("authorization"),
        Some("Bearer tok")
    );
}

#[tokio::test]
async fn readiness_is_a_200_only() {
    let fake = FakeAlertmanager::start(
        vec![Reply::status("200 OK"), Reply::status("204 No Content")],
        Reply::status("503 Service Unavailable"),
    )
    .await;
    let client = client(&settings(&fake.url(), SECONDS_5, SECONDS_2));
    client.ready().await.expect("ready");
    assert_eq!(
        client.ready().await.expect_err("204").status(),
        Some(StatusCode::NO_CONTENT)
    );
    assert_eq!(
        client.ready().await.expect_err("503").status(),
        Some(StatusCode::SERVICE_UNAVAILABLE)
    );
}

/// An upstream that echoes the credentials in its reason phrase and its body: nothing of either
/// reaches the error, its text or the client's `Debug`.
#[tokio::test]
async fn nothing_the_upstream_writes_reaches_the_error() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::with_body(
            &format!("500 Bearer {SENTINEL}"),
            &format!("Authorization: Bearer {SENTINEL}"),
        ),
    )
    .await;
    let mut settings = settings(&fake.url(), SECONDS_5, SECONDS_2);
    settings.auth = Auth::Bearer(Secret::new(SENTINEL));
    let client = client(&settings);
    let error = client.post_alerts(&alerts()).await.expect_err("a failure");
    let shown = format!("{error} {error:?} {client:?}");
    assert!(!shown.contains(SENTINEL), "{shown}");
    assert_eq!(
        error.to_string(),
        "Alertmanager answered 500 Internal Server Error"
    );
}

#[test]
fn the_backoff_doubles_up_to_a_second() {
    assert_eq!(
        (1..=5).map(backoff).collect::<Vec<_>>(),
        [200, 400, 800, 1000, 1000].map(Duration::from_millis)
    );
}

#[expect(clippy::disallowed_methods, reason = "a test writes its fixture files")]
fn write(dir: &tempfile::TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, content).expect("a fixture file");
    path
}
