# The Rust port

gotilert 2.0 is a Rust rewrite of the 1.x Go gateway. The Rust code lands beside the Go code, under
commit types that do not release (`build`, `test`, `ci`, `chore`, `docs`), and the Go binary
keeps shipping until one breaking cutover commit. This page records the decisions behind the port
and maps every Go test to the Rust test that replaces it; the user-facing changes go to
`docs/migration.md` at the cutover.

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
| `config.TestValidateDefaultsSeverityMapRequired` | pending | 1 |
| `config.TestValidateSetsDefaultAlertName` | pending | 1 |
| `config.TestValidateAppsAppNameRequired` | pending | 1 |
| `config.TestValidateAppsNormalizesSeverityMap` | pending | 1 |
| `config.TestValidateDefaultsTTLMustBePositive` | pending | 1 |
| `main.TestSeverityForPriorityExactMatch` | pending | 1 |
| `main.TestSeverityForPriorityClosestLower` | pending | 1 |
| `main.TestSeverityForPriorityBelowAllChoosesSmallestKey` | pending | 1 |
| `gotify.TestExtrasAnnotationsExtractsWellKnownKeys` | pending | 1 |
| `gotify.TestExtrasAnnotationsIgnoresNonStringValues` | pending | 1 |
| `gotify.TestExtrasAnnotationsEmptyExtras` | pending | 1 |
| `gotify.TestParseMessageRequestJSONDefaultsPriority` | pending | 1 |
| `gotify.TestParseMessageRequestJSONMissingMessage` | pending | 1 |
| `gotify.TestParseMessageRequestForm` | pending | 1 |
| `gotify.TestParseMessageRequestUnsupportedContentType` | pending | 1 |
| `gotify.TestParseMessageRequestJSONNegativePriority` | pending | 1 |
| `gotify.TestParseMessageRequestFormNegativePriority` | pending | 1 |
| `alertmanager.TestShouldRetryContextCanceledFalse` | pending | 2 |
| `alertmanager.TestShouldRetryContextDeadlineExceededFalse` | pending | 2 |
| `alertmanager.TestShouldRetryTimeoutTrue` | pending | 2 |
| `alertmanager.TestShouldRetryOpErrorTrue` | pending | 2 |
| `alertmanager.TestShouldRetryX509UnknownAuthorityFalse` | pending | 2 |
| `alertmanager.TestShouldRetryTLSRecordHeaderFalse` | pending | 2 |
| `alertmanager.TestPostAlertsRetriesOn500AndEventuallySucceeds` | pending | 2 |
| `alertmanager.TestPostAlertsRetriesAfterAttemptTimeout` | pending | 2 |
| `alertmanager.TestPostAlertsDoesNotRetryOn400` | pending | 2 |
| `alertmanager.TestClientBasicAuthAppliedToReadyAndPostAlerts` | pending | 2 |
| `alertmanager.TestClientUnauthorizedReturnsStatusErrorWithBody` | pending | 2 |
| `server.TestAuthTokenPrecedenceHeaderWins` | pending | 3 |
| `server.TestAuthTokenPrecedenceQuerySecond` | pending | 3 |
| `server.TestAuthTokenPrecedenceBearerLast` | pending | 3 |
| `server.TestAuthUnknownTokenForbidden` | pending | 3 |
| `server.TestRequestMetricsLabelBoundedRoutes` | pending | 3 |

## Deferred workspace files

swarm-scheduler-exporter's `.gitattributes` exists only to keep byte-for-byte wire captures out of
line-end conversion. The port has no such fixture yet, so the file is added with the first one
rather than as an empty copy.

## Meta-tests

The Go meta-tests under `test/` keep guarding the Go tree until the cutover. The `meta` crate
starts with `workspace_lints` (every member opts into `[workspace.lints]`), `rust_common_pins`
(one rust-common tag) and `rust_common_boundary` (one package per crate crossing rust-common's
API). The boundary check's negative controls plant a split beside service-kit's packages, so they
arrive with the phase that makes service-kit a dependency.
