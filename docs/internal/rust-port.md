# The Rust port

gotilert 2.0 is a Rust rewrite of the 1.x Go gateway. The Rust code landed beside the Go code,
under commit types that do not release (`build`, `test`, `ci`, `chore`, `docs`), and replaced it
in one breaking cutover commit. This page records the decisions behind the port and maps every Go
test to the Rust test that replaces it; the user-facing changes are in `docs/migration.md`.

## Shared crates

The port builds on the crates shared with swarm-scheduler-exporter, swarm-device-access and
bitgauge, from [rust-common](https://github.com/leinardi/rust-common), pinned by release tag.
`make rust-pin-bump TAG=vX.Y.Z` moves the pin and the next line together.

The current pin is v4.0.0. <!-- rust-pin-current -->

## Decisions

The port is a breaking major, idiomatic rather than a drop-in replacement: no Go quirk is
reproduced for its own sake, and every user-facing difference is listed in the migration guide.

- **Command line**: `--config <path>` (default `/etc/gotilert/config.yaml`) and `--healthcheck`,
  as swarm-scheduler-exporter's. The 1.x flags (`--config.file`, `--log-*`, `--version`) and any
  single-dash spelling are refused with the replacement named. Exit codes: 0 clean shutdown, 1 a
  configuration or runtime error, 2 the command line.
- **Configuration**: bitgauge's loader (rust-common's config-layer): YAML plus a `GOTILERT_`
  environment overlay with `__` nesting, snake_case keys, unknown keys and nulls refused, every
  problem collected and logged. `apps` is a list of `{name, token | token_file, ...}` and
  `severity_from_priority` a list of `{priority, severity}`. A missing default config file is an
  empty tree (validation then fails); a missing explicit one is an error. Problems never echo the
  input: a misplaced token must not reach the log.
- **Logging**: bitgauge's logger (rust-common's tracing-setup), text or JSON to stdout;
  dependency crates' records below info dropped.
- **Errors**: Gotify's error body, `{"error", "errorCode", "errorDescription"}`.
- **Forwarding**: hyper-util's legacy client over rustls on ring, HTTP/1 only, no proxy, no
  redirects; `alertmanager.timeout` bounds the whole forward, `alertmanager.attempt_timeout` one
  attempt. Nothing the upstream sends reaches the logs.
- **Tooling**: swarm-scheduler-exporter's workspace, make-common's `rust.mk`, the cargo
  pre-commit hooks and the `meta` crate. Dropped with the Go code: the suppression ratchet
  (`#[expect(lint, reason)]` with `allow_attributes` denied replaces it), `test/docs` (lychee
  replaces it), the local `setup-*` actions and the `go-style-guide` skill.

## Test mapping

Each ported Rust test names the Go test it replaces in a doc comment (`/// Go: TestX`).

| Go test | Rust test | Phase |
| --- | --- | --- |
| `config.TestValidateDefaultsSeverityMapRequired` | `config::tests::validate::defaults_severity_list_is_required` | 1 |
| `config.TestValidateSetsDefaultAlertName` | `config::tests::validate::a_blank_default_alertname_is_the_default_one` | 1 |
| `config.TestValidateAppsAppNameRequired` | `config::tests::validate::an_app_name_is_required` | 1 |
| `config.TestValidateAppsNormalizesSeverityMap` | `config::tests::validate::severities_are_canonicalised` | 1 |
| `config.TestValidateDefaultsTTLMustBePositive` | `config::tests::validate::the_ttl_must_be_positive` | 1 |
| `main.TestSeverityForPriorityExactMatch` | `alert::tests::severity_exact_match` | 1 |
| `main.TestSeverityForPriorityClosestLower` | `alert::tests::severity_closest_lower` | 1 |
| `main.TestSeverityForPriorityBelowAllChoosesSmallestKey` | `alert::tests::severity_below_all_is_the_lowest_entry` | 1 |
| `gotify.TestExtrasAnnotationsExtractsWellKnownKeys` | `gotify::tests::extras_map_the_well_known_keys` | 1 |
| `gotify.TestExtrasAnnotationsIgnoresNonStringValues` | `gotify::tests::extras_ignore_values_that_are_not_text` | 1 |
| `gotify.TestExtrasAnnotationsEmptyExtras` | `gotify::tests::no_extras_no_annotations` | 1 |
| `gotify.TestParseMessageRequestJSONDefaultsPriority` | `gotify::tests::json_defaults_the_priority` | 1 |
| `gotify.TestParseMessageRequestJSONMissingMessage` | `gotify::tests::json_needs_a_message` | 1 |
| `gotify.TestParseMessageRequestForm` | `gotify::tests::a_form_is_read` | 1 |
| `gotify.TestParseMessageRequestUnsupportedContentType` | `gotify::tests::other_content_types_are_refused` | 1 |
| `gotify.TestParseMessageRequestJSONNegativePriority` | `gotify::tests::json_refuses_a_negative_priority` | 1 |
| `gotify.TestParseMessageRequestFormNegativePriority` | `gotify::tests::a_form_refuses_a_negative_priority` | 1 |
| `alertmanager.TestShouldRetryContextCanceledFalse` | `alertmanager::tests::a_dropped_forward_sends_nothing_more` | 2 |
| `alertmanager.TestShouldRetryContextDeadlineExceededFalse` | `alertmanager::tests::an_upstream_that_always_hangs_fails_at_the_timeout` | 2 |
| `alertmanager.TestShouldRetryTimeoutTrue` | `alertmanager::tests::a_timed_out_attempt_is_retryable` | 2 |
| `alertmanager.TestShouldRetryOpErrorTrue` | `alertmanager::tests::a_refused_connection_is_retryable` | 2 |
| `alertmanager.TestShouldRetryX509UnknownAuthorityFalse` | `alertmanager::tests::an_untrusted_certificate_is_not_retried` | 2 |
| `alertmanager.TestShouldRetryTLSRecordHeaderFalse` | `alertmanager::tests::https_against_a_plain_server_is_not_retried` | 2 |
| `alertmanager.TestPostAlertsRetriesOn500AndEventuallySucceeds` | `alertmanager::tests::a_500_is_retried_until_it_succeeds` | 2 |
| `alertmanager.TestPostAlertsRetriesAfterAttemptTimeout` | `alertmanager::tests::a_timed_out_attempt_is_retried_within_the_budget` | 2 |
| `alertmanager.TestPostAlertsDoesNotRetryOn400` | `alertmanager::tests::a_400_is_not_retried` | 2 |
| `alertmanager.TestClientBasicAuthAppliedToReadyAndPostAlerts` | `alertmanager::tests::basic_credentials_go_to_both_endpoints` | 2 |
| `alertmanager.TestClientUnauthorizedReturnsStatusErrorWithBody` | `alertmanager::tests::a_401_is_a_status_failure_without_the_body` | 2 |
| `server.TestAuthTokenPrecedenceHeaderWins` | `server::tests::the_gotify_key_header_wins` | 3 |
| `server.TestAuthTokenPrecedenceQuerySecond` | `server::tests::the_query_token_comes_second` | 3 |
| `server.TestAuthTokenPrecedenceBearerLast` | `server::tests::the_bearer_token_comes_last` | 3 |
| `server.TestAuthUnknownTokenForbidden` | `server::tests::an_unknown_token_is_forbidden` | 3 |
| `server.TestRequestMetricsLabelBoundedRoutes` | `server::tests::request_metrics_label_bounded_routes` | 3 |

## Deliberate differences

Behaviour that differs from 1.x on purpose; the user-facing ones are in `docs/migration.md`.

- **Configuration problems** name the key by its schema path and its source, never the value: a
  key the schema does not know is reported under its known parent (`unknown key under apps[0]`),
  without its name, since a 1.x file keys `apps` by token. A YAML parser error is reported as
  `invalid YAML` and its location only, since serde-saphyr's message quotes a duplicate key.
- **`severity_from_priority`** is a list of `{priority, severity}`: config-layer refuses a mapping
  key that is not text, so 1.x's `5: warning` no longer parses (the file is refused as invalid
  YAML). A priority listed twice is refused.
- **`apps` and `severity_from_priority`** come from the file only: the environment overlay builds
  maps, which would replace a YAML list. Any `GOTILERT_APPS__*` variable is refused.
- **A required key that was written but did not decode** is reported once, for its decoding, not a
  second time as missing.
- **`server.listen_address`** takes an IP literal or nothing (every interface); 1.x resolved a host
  name. Port 0 is refused. Unset, it is `:8008`; an unset 1.x `listenAddr` meant port 80.
- **Labels** (`defaults.labels`, `apps[].labels`) must have Prometheus label names
  (`[a-zA-Z_][a-zA-Z0-9_]*`) and text values; 1.x passed any name and value on to Alertmanager.
- **`log.level` and `log.format`** take only their exact lower-case values (`debug`, `info`,
  `warn`, `error`; `text`, `json`); 1.x also took other cases, `warning`, `fatal` and `panic`.
- **`alertmanager.url`** refuses credentials, a query and a fragment; its path is kept as the base
  of `/api/v2/alerts` and `/-/ready`.
- **App tokens** may not be blank or start or end with white space, and two apps may not share
  one; `token_file` and the `*_file` keys are read trimmed.
- **A form body** is read from the body only: 1.x's `FormValue` also read the URL query, so a
  `?message=` parameter is ignored now. The first value of a repeated field counts, as in 1.x.
- **A JSON body** is decoded strictly: a field name in another case is not the field (1.x's
  `encoding/json` matched it case-insensitively), and a field given twice is refused (1.x took the
  last). `priority` must be an integer, as in 1.x.
- **Forwarding budget**: `alertmanager.timeout` (default 5s; unset in 1.x, it meant no overall
  limit) still bounds the whole forward, retries and backoff included, but each attempt is now
  bounded by `attempt_timeout` (default `min(2s, timeout)`) where 1.x gave every attempt the whole
  `timeout`; a retry starts only when the budget left exceeds its backoff.
- **Upstream answers** are decided on their status alone and their body is never read: a 2xx is a
  success as soon as its headers arrive, so a stalled success body can no longer turn into a
  timeout and a retry. 1.x kept up to 64 KiB of an error body and logged it; the port keeps the
  code and words it with the standard reason, since an upstream may echo request headers.
- **The ready probe** must answer exactly 200 within 2s, as in 1.x.
- **The client** is HTTP/1 only, reads no proxy variable and follows no redirect; it trusts the
  system's roots plus `ca_file` (new). `insecure_skip_verify` still checks the handshake
  signatures. A TLS failure (an untrusted certificate, HTTPS against a plain server) is never
  retried, as in 1.x. An `https` URL with no trusted certificate at all (an empty or unreadable
  system store and no `ca_file`) refuses to start; a store that cannot be read is logged at warn.
- **Credentials** are sent as configured: 1.x trimmed white space off the user name, the password
  and the bearer token at send time; the port refuses white space around an inline secret and
  trims a `*_file` secret when it reads it. A user name is sent as written.
- **TLS on ring** has no post-quantum key exchange (rustls 0.23.48 deprecates its ring provider
  for that reason); ring keeps aws-lc-sys, which is C, out of the static musl build.
- **Error answers** take Gotify's shape, `{"error", "errorCode", "errorDescription"}`, for every
  status the gateway sends (400, 403, 404, 405, 408, 413, 502); 1.x sent `{"error": "..."}`. A
  405 carries `Allow`, and the probes and `/metrics` now take only `GET` and `HEAD` (1.x answered
  any method). An unknown path is a JSON 404, not net/http's text one.
- **The message body** is read only after the token is accepted, at most 1 MiB (as in 1.x, now
  answered 413 rather than 400) and within 10 s of the head (new: 408). Both close the connection.
- **The answer's `date`** is the alert's `startsAt`: one clock read for both, where 1.x read the
  clock twice.
- **The request log** keeps 1.x's fields (method, path without the query, status, duration); the
  duration is written as Rust's `Debug` of a `Duration` (`1.2ms`).
- **`/metrics`** is OpenMetrics text (`application/openmetrics-text`, ending in `# EOF`) where
  1.x served the Prometheus text format: the sample names are unchanged, but a counter's `# TYPE`
  and `# HELP` name the family without `_total`. `gotilert_build_info` and the `process_*`
  families are new: 1.x's registry held neither, nor any `go_*` family.
- **Exit codes**: 1.x exited 0 without starting when no `--config.file` was given, and 1 for any
  error, flags included. The port reads `/etc/gotilert/config.yaml` when `--config` is not given
  (a missing default file is an empty configuration, which then fails validation: exit 1), exits
  1 for a configuration or startup error and 2 for a refused command line.
- **Shutdown**: SIGINT or SIGTERM stops accepting and drains the requests in flight for at most
  `server.shutdown_timeout`; what is still open then is cut, logged at warn, and the exit is
  still 0 (1.x returned the shutdown error and exited 1).
- **`--healthcheck`** (new) probes `/healthz` on `server.listen_address`, read from the same
  configuration and environment, for the image's `HEALTHCHECK`; only that key has to be valid.
- **The summary** cut from a long message counts 120 characters, not 120 bytes, so it never splits
  a character.

## Test doubles

The client's tests run against a fake Alertmanager written on raw TCP
(`src/test_support/fake_alertmanager.rs`) rather than an axum server: only raw bytes can send a
custom reason phrase, a body that stalls after the headers, or an answer that never comes. A test
whose fake answers runs on the real clock: a paused clock jumps to the next timer whenever the
loopback I/O is not ready yet. Only a test whose fake never answers runs paused.

The black-box tests (`tests/gateway.rs`) run the built binary against the same fake, included
with `#[path]` rather than copied, on a multi-thread runtime so the fake keeps answering while a
test waits on the child process. They cover JSON and form messages, the token precedence, a
retried 503, the base path, a clean and a cut shutdown, the healthcheck, and the exit codes of a
refused configuration (1) and command line (2).

## Deferred workspace files

swarm-scheduler-exporter's `.gitattributes` exists only to keep byte-for-byte wire captures out of
line-end conversion. The port has no such fixture yet, so the file is added with the first one
rather than as an empty copy.

## Meta-tests

The `meta` crate replaced the Go meta-tests under `test/`: `workspace_lints` (every member opts
into `[workspace.lints]`), `rust_common_pins` (one rust-common tag), `rust_common_boundary` (one
package per crate crossing rust-common's API, with two negative controls: a second
prometheus-client, and one declared beside service-kit's re-export), `toolchain` (the pins and the
whole-tree hooks), `dockerfiles` (the image's stages, posture, labels and build context),
`vacuous_flags`, `ci_gates` (with a check that the `ci-result` aggregator's jq filter decides as
its comment says) and `license_headers` (which drives `scripts/check-license-headers.sh` in
scratch repositories). The release tooling moved over before the cutover, in the same pull
request, so nothing shipped early.
