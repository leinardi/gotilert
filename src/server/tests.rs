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

//! The server: the ported Go tests first (token precedence, the bounded metric labels), then the
//! answers, the body limits over real TCP, the probes and the secrets.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use bytes::Bytes;
use clock::FakeClock;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use service_kit::BuildInfo;
use service_kit::http::Lifecycle;
use service_kit::tower_service::Service as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;
use tracing_setup::testing::Capture;

use super::{Gateway, MAX_BODY_BYTES, app_id, bind, router, serve};
use crate::alertmanager::Client;
use crate::config::{
    Alertmanager, App, Auth, Defaults, ListenAddress, Secret, Severity, SeverityMap, Tls,
};
use crate::forward::Forwarder;
use crate::logger::{Format, to_writer};
use crate::metrics::Metrics;
use crate::test_support::fake_alertmanager::{FakeAlertmanager, Reply};

const SENTINEL: &str = "s3cr3t-sentinel";

const BUILD: BuildInfo = BuildInfo {
    version: "test",
    commit: "none",
    date: "unknown",
};

/// 2026-01-01T00:00:00Z.
const NOW: i64 = 1_767_225_600;

fn app(token: &str, name: &str) -> App {
    App {
        name: name.to_owned(),
        token: Secret::new(token),
        alertname: None,
        labels: [("team".to_owned(), "ops".to_owned())].into(),
        severity_from_priority: None,
    }
}

fn defaults() -> Defaults {
    Defaults {
        alertname: "GotilertNotification".to_owned(),
        ttl: Duration::from_secs(300),
        labels: [("source".to_owned(), "gotilert".to_owned())].into(),
        severity_from_priority: SeverityMap::new(
            [
                (0, Severity::Info),
                (5, Severity::Warning),
                (8, Severity::Critical),
            ]
            .into(),
        )
        .expect("a non-empty list"),
    }
}

/// A test gateway in front of `fake`.
struct Harness {
    router: Router,
    metrics: Arc<Metrics>,
}

fn harness(apps: &[App], fake: &FakeAlertmanager) -> Harness {
    harness_with(apps, fake, Auth::None, super::BODY_READ_TIMEOUT)
}

fn harness_with(
    apps: &[App],
    fake: &FakeAlertmanager,
    auth: Auth,
    body_timeout: Duration,
) -> Harness {
    let settings = Alertmanager {
        url: fake.url().parse().expect("a valid URL"),
        timeout: Duration::from_secs(2),
        attempt_timeout: Duration::from_secs(1),
        auth,
        tls: Tls::default(),
    };
    let metrics = Arc::new(Metrics::new(BUILD));
    let forwarder = Forwarder::new(
        Client::new(&settings).expect("a client"),
        defaults(),
        settings.url.to_string(),
        Arc::clone(&metrics),
    );
    let clock = FakeClock::new(Timestamp::from_second(NOW).expect("a time"));
    let gateway = Gateway::new(apps, forwarder, Arc::clone(&metrics), Arc::new(clock))
        .with_body_timeout(body_timeout);
    Harness {
        router: router(Arc::new(gateway)),
        metrics,
    }
}

/// The answer to `request`, in process.
async fn call(router: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let mut router = router.clone();
    let response = router.call(request).await.expect("a router never fails");
    let (parts, body) = response.into_parts();
    let body = body.collect().await.expect("a body").to_bytes();
    (parts.status, parts.headers, body)
}

fn json(body: &Bytes) -> serde_json::Value {
    serde_json::from_slice(body).expect("a JSON body")
}

fn message(uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
}

const HELLO: &str = r#"{"message":"hello"}"#;

async fn ok_upstream() -> FakeAlertmanager {
    FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await
}

/// The `app` label of every alert the fake received.
fn forwarded_apps(fake: &FakeAlertmanager) -> Vec<String> {
    fake.requests()
        .iter()
        .filter(|request| request.path == "/api/v2/alerts")
        .map(|request| {
            let alerts: serde_json::Value = serde_json::from_slice(&request.body).expect("JSON");
            alerts[0]["labels"]["app"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// Go: `TestAuthTokenPrecedenceHeaderWins`. Each token belongs to another app, so the alert
/// shows which one won.
#[tokio::test]
async fn the_gotify_key_header_wins() {
    let fake = ok_upstream().await;
    let apps = [
        app("HEADER", "header-app"),
        app("QUERY", "query-app"),
        app("BEARER", "bearer-app"),
    ];
    let harness = harness(&apps, &fake);
    let request = message("/message?token=QUERY")
        .header("X-Gotify-Key", "HEADER")
        .header(header::AUTHORIZATION, "Bearer BEARER")
        .body(Body::from(HELLO))
        .expect("a request");
    let (status, _, body) = call(&harness.router, request).await;
    assert_eq!(status, StatusCode::OK, "{body:?}");
    assert_eq!(forwarded_apps(&fake), ["header-app"]);
}

/// Go: `TestAuthTokenPrecedenceQuerySecond`
#[tokio::test]
async fn the_query_token_comes_second() {
    let fake = ok_upstream().await;
    let apps = [app("QUERY", "query-app"), app("BEARER", "bearer-app")];
    let harness = harness(&apps, &fake);
    let request = message("/message?token=QUERY")
        .header(header::AUTHORIZATION, "Bearer BEARER")
        .body(Body::from(HELLO))
        .expect("a request");
    let (status, _, body) = call(&harness.router, request).await;
    assert_eq!(status, StatusCode::OK, "{body:?}");
    assert_eq!(forwarded_apps(&fake), ["query-app"]);
}

/// Go: `TestAuthTokenPrecedenceBearerLast`. The scheme is matched in any case.
#[tokio::test]
async fn the_bearer_token_comes_last() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("BEARER", "bearer-app")], &fake);
    for authorization in ["Bearer BEARER", "bearer  BEARER ", "BEARER BEARER"] {
        let request = message("/message")
            .header(header::AUTHORIZATION, authorization)
            .body(Body::from(HELLO))
            .expect("a request");
        let (status, _, body) = call(&harness.router, request).await;
        assert_eq!(status, StatusCode::OK, "{authorization}: {body:?}");
    }
    assert_eq!(forwarded_apps(&fake).len(), 3);
}

/// Go: `TestAuthUnknownTokenForbidden`. Nothing is read or forwarded.
#[tokio::test]
async fn an_unknown_token_is_forbidden() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("KNOWN", "app")], &fake);
    let request = message("/message")
        .header("X-Gotify-Key", "WRONG")
        .body(Body::from(HELLO))
        .expect("a request");
    let (status, headers, body) = call(&harness.router, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).expect("a content type"),
        "application/json; charset=utf-8"
    );
    assert_eq!(
        json(&body),
        serde_json::json!({
            "error": "Forbidden",
            "errorCode": 403,
            "errorDescription": "missing or invalid token",
        })
    );
    assert!(fake.requests().is_empty());
}

/// No token anywhere, or only white space, or a scheme other than Bearer: forbidden. An empty
/// header does not hide the query's token.
#[tokio::test]
async fn a_missing_token_is_forbidden() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("KNOWN", "app")], &fake);
    let refused = [
        message("/message"),
        message("/message?token=%20").header("X-Gotify-Key", "  "),
        message("/message").header(header::AUTHORIZATION, "Basic KNOWN"),
        message("/message").header(header::AUTHORIZATION, "Bearer   "),
        message("/message").header(header::AUTHORIZATION, "BearerKNOWN"),
    ];
    for request in refused {
        let request = request.body(Body::from(HELLO)).expect("a request");
        let (status, _, _) = call(&harness.router, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert!(fake.requests().is_empty());
    let request = message("/message?token=KNOWN")
        .header("X-Gotify-Key", "")
        .body(Body::from(HELLO))
        .expect("a request");
    assert_eq!(call(&harness.router, request).await.0, StatusCode::OK);
}

/// Go: `TestRequestMetricsLabelBoundedRoutes`. Any client can send any path and any method
/// token, so neither may become a label value as sent.
#[tokio::test]
async fn request_metrics_label_bounded_routes() {
    let fake = ok_upstream().await;
    let harness = harness(&[], &fake);
    for target in ["/random-1", "/random-2/deeper", "/healthz"] {
        let request = Request::get(target).body(Body::empty()).expect("a request");
        call(&harness.router, request).await;
    }
    let brew = Request::builder()
        .method(Method::from_bytes(b"BREW").expect("a method token"))
        .uri("/healthz")
        .body(Body::empty())
        .expect("a request");
    call(&harness.router, brew).await;
    let scrape = Request::get("/metrics")
        .body(Body::empty())
        .expect("a request");
    let (status, headers, body) = call(&harness.router, scrape).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).expect("a content type"),
        crate::metrics::CONTENT_TYPE
    );
    let exposition = String::from_utf8(body.to_vec()).expect("text");
    for want in [
        r#"path="unmatched""#,
        r#"path="/healthz""#,
        r#"method="OTHER""#,
    ] {
        assert!(
            exposition.contains(want),
            "metrics lack {want}:\n{exposition}"
        );
    }
    for unwanted in ["random-1", "random-2", r#"method="BREW""#] {
        assert!(
            !exposition.contains(unwanted),
            "metrics carry the raw request value {unwanted}:\n{exposition}"
        );
    }
}

/// The answer is Gotify's: an id counted from 1, the app's id, the message, the priority and
/// the clock's date; the title and extras only when given. The alert carries the same id and
/// starts at the same time.
#[tokio::test]
async fn an_accepted_message_is_answered_as_gotify_does() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "truenas")], &fake);
    let first = message("/message")
        .header("X-Gotify-Key", "T")
        .body(Body::from(HELLO))
        .expect("a request");
    let (status, _, body) = call(&harness.router, first).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json(&body),
        serde_json::json!({
            "id": 1,
            "appid": app_id("truenas"),
            "message": "hello",
            "priority": 5,
            "date": "2026-01-01T00:00:00Z",
        })
    );
    let second = message("/message")
        .header("X-Gotify-Key", "T")
        .body(Body::from(
            r#"{"message":"disk","title":"Pool","priority":8,"extras":{"client::notification":{"click":{"url":"https://nas"}}}}"#,
        ))
        .expect("a request");
    let (status, _, body) = call(&harness.router, second).await;
    assert_eq!(status, StatusCode::OK);
    let answer = json(&body);
    assert_eq!(answer["id"], 2);
    assert_eq!(answer["title"], "Pool");
    assert_eq!(
        answer["extras"]["client::notification"]["click"]["url"],
        "https://nas"
    );
    let requests = fake.requests();
    let alert: serde_json::Value = serde_json::from_slice(&requests[1].body).expect("JSON");
    let labels = &alert[0]["labels"];
    assert_eq!(labels["gotilert_id"], "2");
    assert_eq!(labels["app"], "truenas");
    assert_eq!(labels["severity"], "critical");
    assert_eq!(labels["priority"], "8");
    assert_eq!(labels["alertname"], "GotilertNotification");
    assert_eq!(labels["team"], "ops");
    assert_eq!(labels["source"], "gotilert");
    assert_eq!(alert[0]["startsAt"], "2026-01-01T00:00:00Z");
    let exposition = harness.metrics.render();
    assert!(
        exposition.contains(r#"gotilert_forwarded_alerts_total{app="truenas"} 2"#),
        "{exposition}"
    );
}

/// An app's own alertname and severity list replace the defaults; its labels lie over the
/// defaults'; the computed labels win over both; every message gets its own `gotilert_id`.
#[tokio::test]
async fn each_app_forwards_its_own_mapping() {
    let fake = ok_upstream().await;
    let own = App {
        alertname: Some("NasAlert".to_owned()),
        labels: [
            ("team".to_owned(), "storage".to_owned()),
            ("app".to_owned(), "planted".to_owned()),
        ]
        .into(),
        severity_from_priority: SeverityMap::new([(0, Severity::Warning)].into()),
        ..app("OWN", "truenas")
    };
    let harness = harness(&[own, app("PLAIN", "plain")], &fake);
    for (token, priority) in [("OWN", 9), ("PLAIN", 2)] {
        let request = message("/message")
            .header("X-Gotify-Key", token)
            .body(Body::from(format!(
                r#"{{"message":"hi","priority":{priority}}}"#
            )))
            .expect("a request");
        assert_eq!(call(&harness.router, request).await.0, StatusCode::OK);
    }
    let labels: Vec<serde_json::Value> = fake
        .requests()
        .iter()
        .map(|request| {
            let alerts: serde_json::Value = serde_json::from_slice(&request.body).expect("JSON");
            alerts[0]["labels"].clone()
        })
        .collect();
    assert_eq!(
        labels,
        [
            serde_json::json!({
                "alertname": "NasAlert",
                "app": "truenas",
                "gotilert_id": "1",
                "priority": "9",
                "severity": "warning",
                "source": "gotilert",
                "team": "storage",
            }),
            serde_json::json!({
                "alertname": "GotilertNotification",
                "app": "plain",
                "gotilert_id": "2",
                "priority": "2",
                "severity": "info",
                "source": "gotilert",
                "team": "ops",
            }),
        ]
    );
}

/// Without a host the listener takes every interface, IPv4 clients included, whatever
/// `net.ipv6.bindv6only` says.
#[tokio::test]
async fn a_hostless_address_listens_on_every_interface() {
    let listener = bind(ListenAddress {
        host: None,
        port: 0,
    })
    .expect("a listener");
    let port = listener.local_addr().expect("an address").port();
    let accepting = tokio::spawn(async move {
        for _ in 0..2 {
            let _ = listener.accept().await;
        }
    });
    TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("an IPv4 connection");
    // Where the runner has an IPv6 loopback, the listener must take its clients too.
    if std::net::TcpListener::bind(("::1", 0)).is_ok() {
        TcpStream::connect(("::1", port))
            .await
            .expect("an IPv6 connection");
    }
    accepting.abort();
}

/// An address in use is a listen error that names it.
#[tokio::test]
async fn an_address_in_use_is_named() {
    let taken = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = taken.local_addr().expect("an address").port();
    let error = bind(ListenAddress {
        host: Some([127, 0, 0, 1].into()),
        port,
    })
    .expect_err("the port is taken");
    assert!(
        error
            .to_string()
            .starts_with(&format!("cannot listen on 127.0.0.1:{port}: ")),
        "{error}"
    );
}

/// FNV-1a (32-bit) test vectors.
#[test]
fn app_ids_are_fnv1a() {
    assert_eq!(app_id(""), 0x811c_9dc5);
    assert_eq!(app_id("a"), 0xe40c_292c);
    assert_eq!(app_id("foobar"), 0xbf9c_f968);
}

/// A body that does not parse is a 400 in Gotify's shape, after authentication, and nothing is
/// forwarded.
#[tokio::test]
async fn a_body_that_does_not_parse_is_a_400() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "app")], &fake);
    for (content_type, body, description) in [
        (
            "application/json",
            r#"{"title":"x"}"#,
            "message is required",
        ),
        (
            "text/plain",
            "hello",
            "unsupported content type: send application/json or \
             application/x-www-form-urlencoded",
        ),
        (
            "application/x-www-form-urlencoded",
            "message=hi&priority=-1",
            "invalid priority: want a whole number from 0",
        ),
    ] {
        let request = Request::post("/message")
            .header(header::CONTENT_TYPE, content_type)
            .header("X-Gotify-Key", "T")
            .body(Body::from(body))
            .expect("a request");
        let (status, _, answer) = call(&harness.router, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let answer = json(&answer);
        assert_eq!(answer["error"], "Bad Request");
        assert_eq!(answer["errorCode"], 400);
        assert_eq!(answer["errorDescription"], description);
    }
    assert!(fake.requests().is_empty());
}

/// Only `POST` reaches `/message`; the probes take `GET` and `HEAD`; an unknown path is a 404.
/// All in Gotify's shape, the 405s with `Allow`.
#[tokio::test]
async fn other_methods_and_paths_are_refused_in_gotify_shape() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "app")], &fake);
    let get = Request::get("/message?token=T")
        .body(Body::empty())
        .expect("a request");
    let (status, headers, body) = call(&harness.router, get).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(headers.get(header::ALLOW).expect("Allow"), "POST");
    assert_eq!(json(&body)["errorCode"], 405);
    let post = Request::post("/healthz")
        .body(Body::empty())
        .expect("a request");
    let (status, headers, _) = call(&harness.router, post).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(headers.get(header::ALLOW).expect("Allow"), "GET, HEAD");
    let head = Request::head("/healthz")
        .body(Body::empty())
        .expect("a request");
    assert_eq!(call(&harness.router, head).await.0, StatusCode::OK);
    let unknown = Request::get("/application")
        .body(Body::empty())
        .expect("a request");
    let (status, _, body) = call(&harness.router, unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json(&body)["error"], "Not Found");
    assert!(fake.requests().is_empty());
}

/// A body of exactly 1 MiB is read; one byte more is a 413 that closes the connection, before
/// anything is forwarded.
#[tokio::test]
async fn the_body_is_capped_at_one_mebibyte() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "app")], &fake);
    let frame = r#"{"message":""}"#;
    let fill = MAX_BODY_BYTES - frame.len();
    let exact = format!(r#"{{"message":"{}"}}"#, "a".repeat(fill));
    assert_eq!(exact.len(), MAX_BODY_BYTES);
    let request = message("/message")
        .header("X-Gotify-Key", "T")
        .body(Body::from(exact))
        .expect("a request");
    assert_eq!(call(&harness.router, request).await.0, StatusCode::OK);
    let over = format!(r#"{{"message":"{}"}}"#, "a".repeat(fill + 1));
    let request = message("/message")
        .header("X-Gotify-Key", "T")
        .body(Body::from(over))
        .expect("a request");
    let (status, headers, body) = call(&harness.router, request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        headers.get(header::CONNECTION).expect("Connection"),
        "close"
    );
    assert_eq!(json(&body)["errorCode"], 413);
    assert_eq!(fake.requests().len(), 1);
}

/// Serves `router` on a loopback port.
async fn served(router: Router) -> (SocketAddr, Lifecycle) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = listener.local_addr().expect("an address");
    let lifecycle = Lifecycle::new();
    let serving = lifecycle.clone();
    tokio::spawn(async move {
        serve(listener, router, &serving, Duration::from_secs(1)).await;
    });
    (address, lifecycle)
}

/// Everything the server sends until it closes, within 5 s.
async fn read_until_closed(stream: &mut TcpStream) -> String {
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut answer))
        .await
        .expect("the server closes the connection")
        .expect("a readable answer");
    String::from_utf8(answer).expect("text")
}

/// A client that sends half a body and stalls is answered 408 at the body timeout, and the
/// connection is closed.
#[tokio::test]
async fn a_stalled_body_is_a_408_that_closes_the_connection() {
    let fake = ok_upstream().await;
    let timeout = Duration::from_millis(300);
    let harness = harness_with(&[app("T", "app")], &fake, Auth::None, timeout);
    let (address, lifecycle) = served(harness.router).await;
    let mut stream = TcpStream::connect(address).await.expect("a connection");
    let start = Instant::now();
    stream
        .write_all(
            b"POST /message HTTP/1.1\r\nHost: gotilert\r\nX-Gotify-Key: T\r\n\
              Content-Type: application/json\r\nContent-Length: 100\r\n\r\n{\"message\"",
        )
        .await
        .expect("a write");
    let answer = read_until_closed(&mut stream).await;
    let elapsed = start.elapsed();
    assert!(
        answer.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
        "{answer}"
    );
    assert!(answer.contains("connection: close\r\n"), "{answer}");
    assert!(answer.contains(r#""errorCode":408"#), "{answer}");
    assert!(elapsed >= timeout, "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
    assert!(fake.requests().is_empty());
    lifecycle.stop();
}

/// An unknown token is refused before the body is read: a client that sends only the head is
/// answered at once, not at the body timeout.
#[tokio::test]
async fn a_403_does_not_wait_for_the_body() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "app")], &fake);
    let (address, lifecycle) = served(harness.router).await;
    let mut stream = TcpStream::connect(address).await.expect("a connection");
    let start = Instant::now();
    stream
        .write_all(
            b"POST /message HTTP/1.1\r\nHost: gotilert\r\nX-Gotify-Key: WRONG\r\n\
              Content-Type: application/json\r\nContent-Length: 100\r\n\r\n",
        )
        .await
        .expect("a write");
    let answer = read_until_closed(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{answer}");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    lifecycle.stop();
}

/// A chunked body that grows past 1 MiB is refused with a 413 once it does, over real TCP.
#[tokio::test]
async fn a_chunked_body_past_the_cap_is_a_413() {
    let fake = ok_upstream().await;
    let harness = harness(&[app("T", "app")], &fake);
    let (address, lifecycle) = served(harness.router).await;
    let stream = TcpStream::connect(address).await.expect("a connection");
    let (mut reader, mut writer) = stream.into_split();
    let sending = tokio::spawn(async move {
        let head = b"POST /message HTTP/1.1\r\nHost: gotilert\r\nX-Gotify-Key: T\r\n\
                     Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = writer.write_all(head).await;
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..17 {
            let size = format!("{:x}\r\n", chunk.len());
            if writer.write_all(size.as_bytes()).await.is_err()
                || writer.write_all(&chunk).await.is_err()
                || writer.write_all(b"\r\n").await.is_err()
            {
                break;
            }
        }
    });
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), reader.read_to_end(&mut answer))
        .await
        .expect("the server closes the connection")
        .expect("a readable answer");
    let answer = String::from_utf8(answer).expect("text");
    assert!(
        answer.starts_with("HTTP/1.1 413 Payload Too Large\r\n"),
        "{answer}"
    );
    assert!(answer.contains(r#""errorCode":413"#), "{answer}");
    sending.abort();
    assert!(fake.requests().is_empty());
    lifecycle.stop();
}

/// `/healthz` is always `ok`; `/readyz` follows Alertmanager's `/-/ready`.
#[tokio::test]
async fn the_probes_answer_in_plain_text() {
    let ready = ok_upstream().await;
    let ready_harness = harness(&[], &ready);
    let (status, headers, body) = call(
        &ready_harness.router,
        Request::get("/readyz")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok\n");
    assert_eq!(
        headers.get(header::CONTENT_TYPE).expect("a content type"),
        "text/plain; charset=utf-8"
    );
    assert_eq!(ready.requests()[0].path, "/-/ready");

    let unready =
        FakeAlertmanager::start(Vec::new(), Reply::status("503 Service Unavailable")).await;
    let harness = harness(&[], &unready);
    let (status, _, body) = call(
        &harness.router,
        Request::get("/readyz")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, "Alertmanager answered 503 Service Unavailable\n");
    let (status, _, body) = call(
        &harness.router,
        Request::get("/healthz")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok\n");
}

/// Logs what `body` does into a capture, and returns it.
async fn captured<F: Future<Output = ()>>(body: F) -> String {
    let capture = Capture::default();
    let dispatch = to_writer(capture.clone(), Format::Json, tracing::Level::DEBUG);
    // A second registered dispatcher makes tracing ask every dispatcher for a callsite's interest
    // instead of the calling thread's default, which a parallel test may not have set yet.
    let _other = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let guard = tracing::dispatcher::set_default(&dispatch);
    tracing::callsite::rebuild_interest_cache();
    body.await;
    drop(guard);
    capture
        .json_lines()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// An upstream that echoes the credentials in its body and its reason phrase: the 502, the
/// metrics and the logs hold none of it; the log has the app, the code and the standard reason.
#[tokio::test]
async fn an_upstream_failure_is_a_502_that_leaks_nothing() {
    let fake = FakeAlertmanager::start(
        Vec::new(),
        Reply::with_body(
            &format!("400 Bearer {SENTINEL}"),
            &format!("Authorization: Bearer {SENTINEL}\n"),
        ),
    )
    .await;
    let harness = harness_with(
        &[app("T", "truenas")],
        &fake,
        Auth::Bearer(Secret::new(SENTINEL)),
        super::BODY_READ_TIMEOUT,
    );
    let router = harness.router.clone();
    let mut answer = None;
    let logs = captured(async {
        let request = message("/message")
            .header("X-Gotify-Key", "T")
            .body(Body::from(HELLO))
            .expect("a request");
        answer = Some(call(&router, request).await);
    })
    .await;
    let (status, _, body) = answer.expect("an answer");
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        json(&body),
        serde_json::json!({
            "error": "Bad Gateway",
            "errorCode": 502,
            "errorDescription": "upstream delivery failed",
        })
    );
    assert_eq!(
        fake.requests()[0].header("authorization"),
        Some(format!("Bearer {SENTINEL}").as_str())
    );
    assert!(!logs.contains(SENTINEL), "{logs}");
    assert!(logs.contains("forward to Alertmanager failed"), "{logs}");
    assert!(logs.contains(r#""app":"truenas""#), "{logs}");
    assert!(logs.contains(r#""status":400"#), "{logs}");
    assert!(logs.contains(r#""reason":"Bad Request""#), "{logs}");
    let exposition = harness.metrics.render();
    assert!(!exposition.contains(SENTINEL));
    assert!(
        exposition.contains(r#"gotilert_upstream_failures_total{app="truenas"} 1"#),
        "{exposition}"
    );
}

/// The request log has the path without its query, so a token sent as `?token=` never reaches
/// it, whether the token is known or not.
#[tokio::test]
async fn a_query_token_is_never_logged() {
    let fake = ok_upstream().await;
    let harness = harness(&[app(SENTINEL, "app")], &fake);
    let router = harness.router.clone();
    let mut statuses = Vec::new();
    let logs = captured(async {
        for token in [SENTINEL.to_owned(), format!("{SENTINEL}-unknown")] {
            let request = message(&format!("/message?token={token}"))
                .body(Body::from(HELLO))
                .expect("a request");
            statuses.push(call(&router, request).await.0);
        }
    })
    .await;
    assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
    assert!(logs.contains("http request"), "{logs}");
    assert!(logs.contains(r#""path":"/message""#), "{logs}");
    assert!(!logs.contains(SENTINEL), "{logs}");
}
