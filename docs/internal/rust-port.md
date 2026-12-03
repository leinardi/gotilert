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

## Deliberate differences

Behaviour that differs from 1.x on purpose; the user-facing ones go to `docs/migration.md` at the
cutover.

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
  name. Port 0 is refused.
- **`alertmanager.url`** refuses credentials, a query and a fragment; its path is kept as the base
  of `/api/v2/alerts` and `/-/ready`.
- **App tokens** may not be blank or start or end with white space, and two apps may not share
  one; `token_file` and the `*_file` keys are read trimmed.
- **A form body** is read from the body only: 1.x's `FormValue` also read the URL query, so a
  `?message=` parameter is ignored now. The first value of a repeated field counts, as in 1.x.
- **A JSON body** is decoded strictly: `priority` must be an integer (not `"5"` or `5.0`), and a
  field name in another case is not the field.
- **The summary** cut from a long message counts 120 characters, not 120 bytes, so it never splits
  a character.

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
