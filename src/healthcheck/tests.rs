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

//! The healthcheck's URL and its answers.

use std::io::Write as _;
use std::path::Path;

use super::{healthz_url, probe, run_healthcheck};
use crate::config::ListenAddress;
use crate::test_support::fake_alertmanager::{FakeAlertmanager, Reply};

fn address(text: &str) -> ListenAddress {
    text.parse().expect("a listen address")
}

#[test]
fn a_wildcard_host_is_probed_on_its_loopback() {
    assert_eq!(
        healthz_url(address(":8008")),
        "http://127.0.0.1:8008/healthz"
    );
    assert_eq!(
        healthz_url(address("0.0.0.0:9")),
        "http://127.0.0.1:9/healthz"
    );
    assert_eq!(healthz_url(address("[::]:9")), "http://[::1]:9/healthz");
    assert_eq!(
        healthz_url(address("10.0.0.2:9")),
        "http://10.0.0.2:9/healthz"
    );
    assert_eq!(
        healthz_url(address("[fd00::2]:9")),
        "http://[fd00::2]:9/healthz"
    );
}

async fn probed(fake: &FakeAlertmanager) -> (i32, String) {
    let mut out = Vec::new();
    let code = probe(&format!("{}/healthz", fake.url()), &mut out).await;
    (code, String::from_utf8(out).expect("text"))
}

#[tokio::test]
async fn only_a_200_is_healthy() {
    let healthy = FakeAlertmanager::start(Vec::new(), Reply::with_body("200 OK", "ok\n")).await;
    assert_eq!(probed(&healthy).await, (0, String::new()));
    assert_eq!(healthy.requests()[0].path, "/healthz");

    let unhealthy = FakeAlertmanager::start(
        Vec::new(),
        Reply::with_body("503 Service Unavailable", "  draining  \nmore\n"),
    )
    .await;
    let (code, out) = probed(&unhealthy).await;
    assert_eq!(code, 1);
    assert_eq!(
        out,
        format!(
            "healthcheck: {}/healthz: 503 Service Unavailable: draining\n",
            unhealthy.url()
        )
    );

    // A redirect to a healthy destination is still not a 200: the probe does not follow it.
    let redirect = FakeAlertmanager::start(
        Vec::new(),
        Reply::Complete {
            status_line: "302 Found".to_owned(),
            headers: vec![("Location".to_owned(), format!("{}/healthz", healthy.url()))],
            body: Vec::new(),
        },
    )
    .await;
    assert_eq!(probed(&redirect).await.0, 1);
    assert_eq!(redirect.requests().len(), 1);
    assert_eq!(healthy.requests().len(), 1);
}

#[tokio::test]
async fn nothing_listening_is_unhealthy() {
    let mut out = Vec::new();
    let code = probe("http://127.0.0.1:1/healthz", &mut out).await;
    assert_eq!(code, 1);
    let out = String::from_utf8(out).expect("text");
    assert!(
        out.starts_with("healthcheck: Get \"http://127.0.0.1:1/healthz\": "),
        "{out}"
    );
}

/// The address comes from the configuration and the environment; nothing else needs to be valid.
#[tokio::test]
async fn the_address_is_read_tolerantly() {
    let healthy = FakeAlertmanager::start(Vec::new(), Reply::status("200 OK")).await;
    let port = healthy.url().rsplit(':').next().expect("a port").to_owned();
    let environment = vec![(
        "GOTILERT_SERVER__LISTEN_ADDRESS".to_owned(),
        format!("127.0.0.1:{port}"),
    )];
    let mut out = Vec::new();
    let missing = Path::new("/nonexistent/gotilert/config.yaml");
    let code = run_healthcheck(missing, false, &environment, &mut out).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));

    let environment = vec![(
        "GOTILERT_SERVER__LISTEN_ADDRESS".to_owned(),
        "localhost:8008".to_owned(),
    )];
    let mut out = Vec::new();
    let code = run_healthcheck(missing, false, &environment, &mut out).await;
    assert_eq!(code, 1);
    let out = String::from_utf8(out).expect("text");
    assert!(
        out.starts_with("healthcheck: server.listen_address (environment variable GOTILERT_SERVER__LISTEN_ADDRESS): "),
        "{out}"
    );

    // A mapping with only an unknown key under server leaves the default address: the probe runs
    // (and fails, nothing listening there in the test), rather than refusing the configuration.
    let mut config = tempfile::Builder::new()
        .suffix(".yaml")
        .tempfile()
        .expect("a config file");
    config
        .write_all(b"server: { bogus: 1 }\n")
        .expect("the configuration");
    let mut out = Vec::new();
    let _ = run_healthcheck(config.path(), true, &[], &mut out).await;
    let out = String::from_utf8(out).expect("text");
    assert!(!out.starts_with("healthcheck: server"), "{out}");

    // A server section that does not decode has no address to probe, not the default one; an
    // unknown key or a bad shutdown_timeout beside a valid address leaves that address usable.
    for (yaml, expected) in [
        ("server: null\n".to_owned(), 1),
        ("server: 8008\n".to_owned(), 1),
        (
            format!(
                "server: {{ listen_address: \"127.0.0.1:{port}\", shutdown_timeout: x, bogus: 1 }}\n"
            ),
            0,
        ),
    ] {
        let mut config = tempfile::Builder::new()
            .suffix(".yaml")
            .tempfile()
            .expect("a config file");
        config
            .write_all(yaml.as_bytes())
            .expect("the configuration");
        let mut out = Vec::new();
        let code = run_healthcheck(config.path(), true, &[], &mut out).await;
        let out = String::from_utf8(out).expect("text");
        assert_eq!(code, expected, "{yaml}{out}");
        if expected == 1 {
            assert!(out.starts_with("healthcheck: server"), "{out}");
        }
    }

    let mut out = Vec::new();
    let code = run_healthcheck(missing, true, &[], &mut out).await;
    assert_eq!(code, 1);
    assert!(
        String::from_utf8_lossy(&out).starts_with("healthcheck: configuration file not found"),
        "{}",
        String::from_utf8_lossy(&out)
    );
}
