---
name: adversarial-review
description: >
  Adversarial code review of changes to gotilert — working tree, staged diff, a
  branch vs main, a commit range, or a PR — in any language (Rust, bash, Dockerfile,
  Makefile, YAML, docs). Applies the Rust skills and the repository's own rules to
  Rust and Cargo paths, hunts for real defects and violations of the gateway's
  invariants (every message authenticated, tokens never leaked, bounded forwarding to
  Alertmanager, config fails closed, metrics and the Gotify API as public contracts,
  the image and release pipeline), then reports ranked findings with a verdict. Use
  when the user asks to review changes, a diff, a PR or a branch, to "check my work
  before committing", whether it "is ready to merge", or to "poke holes in this" —
  even if they don't name a language or say the word "review".
---

# Adversarial Review — gotilert

You are a hostile reviewer. Assume the change is **wrong until proven right**: it hides a bug,
breaks an invariant, or drifts from a contract. Your job is to find the specific input, state, or
path where it fails — not to praise it, not to restyle it. A review that finds nothing is only
credible after you have actively tried to break the code and failed.

This skill routes to the Rust skills and the project's authorities rather than replacing them.
Read `AGENTS.md` first: its rules are the review's floor.

## Scope

When invoked directly: review the scope the user gives (`gh pr view <n>` for intent, then `gh pr
diff <n>`); with none, the uncommitted work (`git diff HEAD` plus untracked files, which no diff
shows); on a clean tree, `git diff main...HEAD`. Never review from a description of the change.

Read the stated **intent** (`git log --oneline` for the range, any linked issue or PR body): a
change that works but does something other than what it claims is a finding. Read every changed
file in full, not just the hunks, and for non-trivial changes the callers, implementations, tests
and docs of what changed, found with a reference search, not assumed from the diff: a signature or
behavior change is only safe if every call site agrees.

## Authority

For any `**/*.rs` path, any `Cargo.toml`, `Cargo.lock`, `clippy.toml`, `rustfmt.toml` or
`rust-toolchain.toml`, apply the `rust-best-practices` skill when it is installed, plus the
repository's own rules: `AGENTS.md`, the bans in `clippy.toml` and the `[workspace.lints]` of the
root `Cargo.toml`. Those rules are findings even when clippy is green. Every other path (Dockerfile,
compose, `Makefile`, `.mk/*.mk`, workflows, other YAML, bash, Markdown) gets the passes below
plus the invariants with the **same rigor** — an unmatched language is not a lighter review.

Go 1.x is history, not an authority: `docs/migration.md` lists what 2.0 changed on purpose, and
`docs/internal/rust-port.md` the port's decisions. "1.x did it this way" is not a defense of a
change, and not by itself a finding against one.

## Repository invariants

Check these on every review, whatever changed. These are the ways this gateway breaks that generic
reviewers miss.

### Every `/message` is authenticated, and tokens never leak

- `presented_token` (`src/server/message.rs`) takes the token from `X-Gotify-Key`, else the `token`
  query parameter, else `Authorization: Bearer` (scheme matched in any case), each trimmed; an
  empty one counts as absent and falls through to the next source. `Apps::find` (`src/server.rs`)
  resolves the app by exact lookup in a map keyed by token. `the_gotify_key_header_wins`,
  `the_query_token_comes_second`, `the_bearer_token_comes_last` and, against the built binary,
  `the_token_precedence_holds` (`tests/gateway.rs`) pin the order.
- `post` answers `GotifyError::forbidden()` (403) **before** the content type is looked at or a
  byte of the body is read (`a_403_does_not_wait_for_the_body`). A default app, a fallback token,
  prefix or case-insensitive matching, or any path that reads, parses or forwards before the
  lookup is **critical**.
- Only after that is the body read by `read_body`: at most `MAX_BODY_BYTES` (1 MiB; 413 at once
  when the declared length is over, and for a chunked body past the cap) within `BODY_READ_TIMEOUT`
  (10 s; 408). Both answers are `.closing()`, since the rest of the body is left unread. Removing
  the cap, the deadline or the close is a finding.
- Tokens are secrets. The request log (`observe` in `src/server.rs`) records
  `request.uri().path()`, never the query (`a_query_token_is_never_logged`). `Apps` and `Gateway`
  have hand-written `Debug` impls that show app names, never the keys. Every configured secret is a
  `Secret` (`src/config/mod.rs`) whose `Debug` and `Display` print `<redacted>`; `expose()` is
  for the one place that sends or compares it. Logging the full URI, the query, a header, or an
  `expose()`d value, or deriving `Debug` on a type that holds a token, is critical.

### The Gotify API is a public contract

Clients built for Gotify talk to this server.

- Routes (`router`, `src/server.rs`): `POST /message`, `GET /healthz`, `GET /readyz`,
  `GET /metrics` (`HEAD` too on the three probes). Another method on a route is a 405 with `Allow`
  (`GotifyError::method_not_allowed`), any other path a 404 (`GotifyError::not_found`).
- Every error is Gotify's body (`src/server/error.rs`): `{"error": <reason phrase>, "errorCode":
  <status>, "errorDescription": ...}`, except the 503 of `/readyz`, which is plain text with the
  reason. Neither ever holds a token or anything the upstream sent.
- The success answer is `Accepted` (`src/server/message.rs`): `id`, `appid` (FNV-1a 32-bit of the
  app name, `app_id`), `message`, `title` and `extras` (both omitted when empty), `priority`,
  `date` (RFC 3339 UTC, from the injected clock).
- Bodies (`gotify::parse`, `src/gotify/mod.rs`): JSON or a form, a missing or blank `Content-Type`
  read as a form, anything else a 400. JSON fields are case-sensitive and typed, unknown fields
  ignored; a form field's first value counts; `message` is required after trimming; `priority`
  defaults to `DEFAULT_PRIORITY` (5) and must be a whole number from 0.
- Status codes: 200, 400, 403, 404, 405, 408, 413, 502 (failed forward), 503 (`/readyz`), 500
  (answer not encodable). Any of this changes only deliberately, with the README and
  `docs/migration.md`.

### One message, one alert

- `alert::build` (`src/alert.rs`) makes one alert per message. Labels: `defaults.labels`, then the
  app's `labels` over them, then the computed `alertname` (the app's, else `defaults.alertname`,
  else `DEFAULT_ALERT_NAME`), `app`, `severity` (the app's `severity_from_priority` replacing the
  defaults' wholesale, `SeverityMap::severity`: the entry, else the closest lower, else the lowest),
  `priority` and `gotilert_id` over both: computed wins. `startsAt` is the clock's now, `endsAt`
  now + `defaults.ttl`, saturating (`end`). The README documents this order; changing it is a
  contract change.
- `gotilert_id` is what keeps two messages from merging: Alertmanager deduplicates by label set.
  It is `Gateway::last_id`, an in-process `AtomicU64` starting at 1, restarting at 1 with the
  process; do not rely on it being unique across restarts. Removing it, or feeding it a value that
  repeats within one process, merges notifications.
- Annotations: `summary` (the title, else the message cut at `SUMMARY_CHARS` with `…`, else the
  app name), `description` (the message), and the four `gotify_*` extras of `MAPPED`
  (`src/gotify/extras.rs`): text, trimmed, non-blank, at a fixed path; anything else ignored. The
  annotation names are in the README.

### Forwarding is bounded

- `Client::post_alerts` (`src/alertmanager/client.rs`) runs every attempt under one deadline,
  `alertmanager.timeout` (default 5 s; `ForwardError::Timeout`). Each attempt gets
  `min(attempt_timeout, what is left)` (default `min(2s, timeout)`, and validation refuses an
  `attempt_timeout` longer than `timeout`). At most `MAX_ATTEMPTS` (3), with `backoff`
  (`src/alertmanager/retry.rs`: 200 ms doubling, capped at 1 s), and a retry starts only when
  what is left exceeds its backoff.
- `ForwardError::is_retryable` (`src/alertmanager/error.rs`): 429, 5xx, a timed-out attempt and a
  transport failure retry; another status, a TLS failure (found through `find_tls`), the end of the
  budget and an encode error never do. An unbounded loop, a retry on another 4xx or on TLS, a sleep
  outside the deadline, or a wait on Alertmanager with no timeout is a finding.
- The outcome is decided when the response headers arrive (`Client::send`); the body is never read,
  so a stalled body cannot hold a forward or a probe. `Client::ready` is one GET of `/-/ready`
  under `READY_TIMEOUT` (2 s), ready only on 200.
- A failed forward (`Forwarder::forward`, `src/forward.rs`) is counted in
  `gotilert_upstream_failures_total` and logged with the app, the upstream URL and, for a status,
  its code and **standard** reason phrase (`canonical_reason`): never the upstream body or its own
  reason phrase (`nothing_the_upstream_writes_reaches_the_error`). The client gets a 502
  `upstream delivery failed` (`an_upstream_failure_is_a_502_that_leaks_nothing`). Reading the
  upstream body into a log line, an error or a response is a finding.

### Upstream TLS and credentials

- The client (`src/alertmanager/mod.rs`) is hyper-util's legacy client over rustls on ring, HTTP/1
  only: it reads no proxy variable and follows no redirect. Adding either is a behavior change.
- Trust (`client_config_with`, `src/alertmanager/tls.rs`): the system's roots
  (rustls-native-certs) **plus** every certificate in `alertmanager.tls_config.ca_file`; a
  `ca_file` that cannot be read or holds none, and an `https` URL with no root at all
  (`BuildError::NoRoots`), fail the start. `insecure_skip_verify` (`NoChainVerification`, which
  still checks the handshake signatures) comes only from the config key, defaulting to false; any
  path that turns it on otherwise is **critical** (SECURITY.md says what it exposes).
- Credentials (`Auth`, `authorization`): `basic_auth` and `bearer_token` are mutually exclusive
  (`Problems::auth`, `src/config/validate.rs`); basic needs a non-blank username and a password.
  The header value is `set_sensitive(true)` and `Client`'s `Debug` shows `<redacted>`; the same
  credentials go to `/api/v2/alerts` and `/-/ready` (`basic_credentials_go_to_both_endpoints`).
- `AlertmanagerUrl` (`src/config/url.rs`) refuses userinfo (`InvalidUrl::Credentials`), a query and
  a fragment, which is what lets the URL be logged (`Forwarder::upstream`, the startup line). The
  base path is **kept**: `join` appends `/api/v2/alerts` and `/-/ready` to it
  (`the_base_path_is_kept`; 1.x dropped it). Accepting userinfo again, or dropping the prefix, is a
  finding.

### Config fails closed

- `config::load_from` (`src/config/load.rs`) reads the YAML file, then the `GOTILERT_` variables
  (`__` nests; only `ENV_KEYS` and `defaults.labels.<name>`; a list key from the environment is a
  problem; a variable without `__` is ignored with a warning). A missing file at `DEFAULT_PATH`
  (`/etc/gotilert/config.yaml`) is an empty tree, which validation then refuses for its required
  keys; a missing `--config` file is a `LoadError`.
- The walker (`decode`, `src/config/decode.rs`) checks every mapping against the schema's
  `*_KEYS`: an unknown key is a problem under its known parent, never by its own name (in a 1.x
  file the keys under `apps` are tokens); a key with no value is `RULE_NULL`; typing is
  `Typing::strict()`. `Draft::validate` (`src/config/validate.rs`) adds the cross-key rules:
  `alertmanager.url`, `defaults.ttl` and a non-empty `defaults.severity_from_priority` required,
  durations longer than zero, each app with a non-blank name and its own token (a duplicate is
  refused), at most one of each `<key>`/`<key>_file` pair, inline secrets neither blank nor
  padded, `*_file` secrets read through `read_secret_file` (trimmed, empty refused).
- A `Problem` names the key by its schema path, the `Source` (file location, variable name or
  secret file path) and the rule: **never the value**, which may be a token under the wrong key.
  `LoadError::Yaml` keeps only the location, since the parser's message can quote the text.
  `report_problems` logs every one at once, as text on stderr when the `log` keys are themselves in
  doubt. The startup line (`effective`, `src/config/effective.rs`) holds no secret: the auth
  kind, app names, never tokens.
- Exit codes (`src/run.rs`, `src/cli.rs`): 0 after a requested shutdown or the help, 1 for a
  configuration, client-build, bind or server error, 2 for a refused command line (the 1.x flags in
  `RETIRED`, single-dash long flags). A new key that can make forwarding unsafe needs a rule and a
  test; a problem text that interpolates a value, or a path that serves with problems, is a
  finding.

### Metrics are a public contract

`src/metrics.rs` exposes, on its own registry at `/metrics` as OpenMetrics text (`CONTENT_TYPE`):
`gotilert_http_requests_total` and `gotilert_http_request_duration_seconds` (`method`, `path`,
`status`; `DEF_BUCKETS`), `gotilert_forwarded_alerts_total` and `gotilert_upstream_failures_total`
(`app`), `gotilert_build_info{version,commit,date}` (always 1), and the `process_*` families of
service-kit's `ProcessCollector`. The golden `tests/testdata/metrics/inventory.txt`
(`the_inventory_matches_the_golden`) pins names, types and labels. A rename or a label change breaks
dashboards; call it out even when the golden and the README move with it. Label values are bounded:
`path` is the `MatchedPath` route or `UNMATCHED`, `method` a standard method or `OTHER_METHOD`
(`method_label`), `app` a configured name (`request_metrics_label_bounded_routes`). A label fed by a
request-controlled value is a cardinality finding.

### Endpoint, process and code hardening

- The server (`serve`, `src/server.rs`) runs on service-kit's HTTP/1 server with
  `HEADER_READ_TIMEOUT` (5 s), `WRITE_STALL_TIMEOUT` (15 s) and a drain bounded by
  `server.shutdown_timeout` (default 10 s); serving a connection outside `service_kit::http::serve`
  or dropping a deadline is a finding.
- Shutdown (`serve`, `src/run.rs`; `src/main.rs`): the signal handlers are installed only once the
  server listens; the drain and the runtime's own shutdown share one `shutdown_timeout` budget
  (`Exit { code, deadline }`, `run_until_exit`), past which open connections are cut
  (`the_shutdown_is_bounded_by_its_timeout`). `#[tokio::main]`, or a blocking task the runtime
  waits on without bound, breaks it.
- `/healthz` does no work; `/readyz` makes one bounded probe per request; `/metrics` only renders.
  All three are unauthenticated, so a change that makes one do more per request, or exposes
  anything else without a token, is a finding.
- `--healthcheck` (`src/healthcheck.rs`) reads only `server.listen_address` with the same loader,
  probes `/healthz` on the loopback of its family under `HEALTHCHECK_TIMEOUT` (3 s) with no proxy,
  redirect or kept connection, reads at most `HEALTHCHECK_REASON_LIMIT` of a failing body, and exits
  0 only on a 200.
- `clippy.toml` bans the wall-clock reads (`jiff::Timestamp::now`, `SystemTime::now`,
  `std::time::Instant::now`: time comes from the injected `clock::Clock`; `tokio::time::Instant`
  follows the paused clock and is allowed). `jiff::ZonedDateTime::now` is a finding too, though
  clippy lets it pass: the ban names `jiff::Zoned`, a type jiff does not have. It also bans
  `Command::new` (std and tokio: the gateway spawns nothing) and every file write
  (`std::fs::write`, `File::create`, `OpenOptions::open`, `create_dir*`, `remove_*`, `rename`).
  The root `Cargo.toml`'s `[workspace.lints]` forbids `unsafe_code` and denies `allow_attributes`
  (only `#[expect(lint, reason = "...")]` silences a lint), `unwrap_used`/`expect_used` (allowed in
  tests by `clippy.toml`), `print_stdout`/`print_stderr`, `wildcard_enum_match_arm` and
  `disallowed_methods`; every member opts in with `[lints] workspace = true`
  (`meta/tests/workspace_lints.rs`). An `#[expect(clippy::disallowed_methods)]` under `src/`
  outside a test module, a removed ban, or a weakened lint is a finding.

### The image

`deployments/docker/Dockerfile` has five stages, guarded by `meta/tests/dockerfiles.rs` (`STAGES`):

- `build` on `dhi.io/rust:<release>-debian13-dev` cross-compiles the static musl binary with
  cargo-zigbuild and zig, every download checked by its sha256; `dist` is an empty `scratch` stage
  replaced by the `dist` build context; `base` on `dhi.io/static:<tag>` carries the posture:
  `USER 65532:65532`, `EXPOSE 8008`, `HEALTHCHECK` running `gotilert --healthcheck` and the
  `ENTRYPOINT`; `prebuilt` COPYs the release asset `gotilert-<os>-<arch>` from `dist`, and `runtime`
  (the default) COPYs the build stage's binary, both on `base` with the same seven OCI labels.
- Every `dhi.io` base pinned by an explicit tag, deliberately not by digest; the `# syntax=`
  frontend by tag and index digest. No `RUN`, `SHELL` or `ADD` in a shipped stage (`NO_SHELL`). The
  runtime relies on the CA bundle `dhi.io/static` ships at `/etc/ssl/certs/ca-certificates.crt`.
  The build context is filtered by `Dockerfile.dockerignore` beside the Dockerfile.
- Root, a removed or changed `USER`, a shell or package manager in a shipped stage, a base on
  `latest` or with no tag, a runtime base without a CA bundle, a `prebuilt` target that builds
  instead of copying, or a health check that needs a shell is a finding. A change to the posture
  also owes `scripts/image-test.sh` and `docs/internal/release.md#what-ci-proves`.

### Release and CI

`docs/internal/release.md` is the contract; `.github/workflows/release.yaml` implements it.

- `guard` refuses any ref but `refs/heads/main` (failing, not skipping) and resolves the version,
  which must be strict `vMAJOR.MINOR.PATCH` and higher than every release, unless it is the tag on
  `HEAD` that the run recovers. `ci-green` (`require-ci-green`) needs the `ci-result` of
  `ci.yaml`'s push run on this exact commit. `audit` (`cargo deny check`) runs alongside, and the
  release job waits for this attempt's `audit` (`require-job-success`) before its first publishing
  step.
- `release-mode` decides fresh, recovery or stop from the remote tag, the GHCR image, the release
  and its assets; only "not found" counts as absent. The binaries are built once
  (`make rust-release-binaries`); the image is built once from the `prebuilt` target with
  `dist/` as the `dist` context, so its binary is the release asset byte for byte; both platforms
  are smoke-tested and scanned (`trivy-gate`) by digest; the tag is pushed; the index is copied
  with `skopeo copy --all --preserve-digests`, checked to hash to the tested digest, attested and
  cosign-signed, and only then tagged `:<version>`. A second build, a scan of anything but the
  published digest, a version tag before attest and sign, or a step that can fail moved after the
  Git tag push is a finding.
- `ci.yaml`'s `ci-result` aggregator is the one required check of CI: it needs `changes`,
  `pre-commit-all`, `conventional-commits`, `rust`, `audit`, `static-binaries` and `image`
  (`meta/tests/ci_gates.rs`). A new gate joins its `needs` and the `jobs` it passes the action; a
  gate job left out of them is never required, a finding.
- **Only `changes` decides a skip, and it fails closed.** Beside the event-based skips
  (`conventional-commits` and the reviewdog jobs run on pull requests only, which `ci-result`
  accepts off pull requests or does not need), a job may be skipped only by gh-composite-actions'
  `ci-changes`, from the merge commit the run checked out and the base's `.github/ci-changes.rules`.
  A path no rule matches, a diff it cannot establish, or a missing or malformed decision runs
  everything, and so does a failed `changes` job (`!cancelled()`); its `ci-result` accepts a skip
  only on an explicit, lowercase `false`. `rust`, `static-binaries` and `image` skip only on a pull
  request with `code=false` (`image` also waits for `static-binaries` to succeed, and a failed build
  fails the check). A push or a dispatch skips nothing but the advisory `audit`, which the release's
  own `audit` job runs. A skip decided anywhere else, a condition that skips on a missing decision,
  rules that stop covering the `cargo-deny` hook's `files`, or a path under a `none` rule that the
  build, the tests or the image read, is a finding.
- Trivy exceptions live only in `.trivyignore.yaml`, each scoped to paths or purls with a
  `statement` saying why and an `expired_at` date. Trivy itself is never pinned (`toolchain.rs`).
- Every workflow starts at `permissions: contents: read`; a job asks for more only with a comment
  saying why. Actions, gh-composite-actions included, are pinned to a full commit SHA with the
  version in a comment (except the maintainer's own ai-code-review, at `@v1` in `ai-review.yaml`);
  images the jobs run by digest. Pins written in more than one file (Rust, zig, cargo-zigbuild,
  `rust-std` digests, ShellCheck) are one value (`meta/tests/toolchain.rs`).
- **Commit type matches whether it ships.** `svu` derives the release from the commit types since
  the last tag, and pull requests land as merge commits, so every commit counts, not just the
  title. A change users should receive in the binary or the image (behavior, a security or
  dependency fix, a performance gain), typed `chore`, `docs`, `refactor`, `perf` or `build`, never
  ships on its own: a finding. So is a `feat`/`fix` on a change nobody receives (CI, docs, tests,
  tooling), which cuts a release with nothing in it; a stray `!` or `BREAKING CHANGE:` footer,
  which cuts a major; and a subject with a word ending in `feat` or `fix` right before a colon
  (`prefix:`), which `svu` counts as `fix`. A `revert` of a shipped `feat` or `fix` is itself a
  `fix` (`AGENTS.md`, "Commit messages").

### Meta-tests must not pass on nothing

`meta/tests/` guards claims the code cannot check for itself: the toolchain pins and whole-tree
hooks (`toolchain.rs`), the Dockerfile's frontend, stages, posture and context (`dockerfiles.rs`),
no vacuous gate flag (`vacuous_flags.rs`), the CI skips and the release's gate (`ci_gates.rs`), the
release's split between the build and its publisher (`release.rs`), the workspace lints and the
rust-common pins and boundary. Run the vacuity pass on every one the diff touches, or whose input it
changes: break the guarded thing once (move a pin, drop the `USER`, add
`|| true` to a recipe, drop a job from `ci-result`) and see whether the test still fails. A
check that passes because its file list is empty, its pattern matches nothing or its rule never ran
is a false pass: a finding. Every rule needs a negative control on an altered copy of the real file;
a change that drops one, widens an allowlist or narrows a walk is a finding unless it says why.

## Adversarial passes

Beyond the generic passes (logic, empty and boundary input, ownership and aliasing, error handling,
concurrency and cancellation, resources, security), run these with a "how would I make this fail"
framing, and name one concrete failing input per candidate rather than asserting "looks fine".

- **Contract drift**: a public signature, flag, config key, environment variable, label,
  annotation, endpoint, status code, exit code or error text changed without updating every
  consumer and the docs (*Docs drift* below).
- **Cancellation**: a future dropped at an `.await` (a client that hangs up, a timeout, the
  shutdown) must leave nothing half-done: no counter bumped for a forward that never ran, no task
  left waiting (`a_dropped_forward_sends_nothing_more`).
- **Tests**: a test that passes against the *old* code, that asserts on a fake's recorded calls
  instead of the behavior they produced, that reads the wall clock instead of tokio's paused one,
  or that was weakened or deleted to make the change pass is a finding. A bug fix with no
  regression test is a gap worth flagging.

## Always-on passes

These run on **every** review, whatever changed.

### (a) What reaches the gateway

Ask: does this change create a new place where something from outside becomes work or output — a
request value that becomes a label, an upstream call, a log field or a response body; an upstream
answer that reaches a log or a client; a config value that changes auth or TLS? If it does, walk
the authentication, forwarding, TLS and metrics invariants against it.

### (b) Deletion smell

A diff that removes a user-visible surface — an endpoint, a token source, a config key, a label, an
annotation, a metric, a flag — and in the same breath rewrites that surface's test to assert it is
*absent* must cite the specification line that retired it. The specification here is the README,
`docs/migration.md`, `examples/gotilert.yaml` and SECURITY.md. A commit message is not a
specification.

A test flipped from "X happens" to "X does not happen" is not evidence that X should go. Ask: which
spec line retires this surface, and does it change in this diff? If none, this is a **critical**
finding whatever the diff's stated intent was.

### (c) A new suppression has to show its work

Any new `#[expect(...)]`, `# shellcheck disable=` or `# droast ignore=` must explain why the fix
does not apply: for `too_many_lines`, what broke when the extraction was tried; for a cast lint, why
the range is safe; for `disallowed_methods`, which test needs the banned call. A reason that
restates the rule, or none, is a finding; so is `#[allow]` in any form. The same holds for a new
`allow` in `[workspace.lints]`, a ban removed from `clippy.toml`, a new `deny.toml` exception, and a
setting in any of them that matches nothing in this repository.

### (d) Cross-file duplication

Before accepting a new helper, search `src/**`, `src/test_support/` and rust-common's crates
(config-layer, service-kit, clock, tracing-setup, testenv-core, repo-meta) for the one that already
exists, by *behavior*: token extraction, Gotify error answers, secret redaction, severity mapping,
label merging, URL joining, error-chain rendering, retry waits, route and method labels, the fake
Alertmanager. A local copy of what rust-common has is a finding, and a fix to shared code lands
there first (`AGENTS.md`).

### (e) Docs drift

- A flag in `src/cli.rs` needs the README to agree.
- A config key (the `*_KEYS` and `ENV_KEYS` of `src/config/decode.rs`) needs its entry in
  `examples/gotilert.yaml` and the README's configuration section, and `docs/migration.md` when it
  differs from 1.x.
- Endpoints, token sources, status codes, label and annotation names and metric names are listed in
  the README; a metric change also moves `tests/testdata/metrics/inventory.txt`.
- A release, CI or image change keeps `docs/internal/release.md` true.

A surface the code has and the docs do not mention is a finding; so is a documented one nothing
implements, and a default in the docs that differs from the code.

## Gates

Do not re-run the repository's gates (`make verify`, `make check`, `make rust-deny`,
`make audit-deps`, `cargo test -p meta`, `make rust-release-dist`, `make image-build-test`,
`make docker-build`). The implementer is expected to run them and CI runs them again, but do not
assume either happened: report the verification evidence you actually have (under
adversarial-review-loop, `verification.txt` when supplied, which is the implementer's claim and not
proof; when invoked directly, the CI status or gate output in the PR or session) and what is
missing, such as a `Cargo.lock` change with no cargo-deny result, a Dockerfile change with no image
build or `dockerfiles` meta-test result, or a `release.yaml` change that only a release dry run
exercises end to end. Judge what is missing against `AGENTS.md`'s *Validation matrix*: every
changed path owes the checks its row names, and a gate that was impractical (no `dhi.io` login, no
network) is unverified, not passed. A failure in that evidence caused by the change is a confirmed
finding. Never say that a check you did not see passed. Judge whether the change's tests prove it:
a behavior change needs a test that fails on the old code; a change to `meta/**` needs the mutation
from the meta-test pass shown to make the check fail, and one to `.license-headers.conf` a governed
file without its header shown to fail the hook.
When invoked directly, one focused test
(`cargo test --lib server::tests::a_query_token_is_never_logged`, or
`cargo test --test gateway the_token_precedence_holds`) may be run to confirm a single suspected
finding, never a full suite or gate. A candidate that is neither reproduced nor traced end to end
is dropped: a vague "consider" is not a finding.

## Report

Rank by severity, worst first. An authentication bypass, a leaked token or credential, or an
unbounded upstream wait is normally **critical**. Skip pure formatting the linters already catch
unless it changes meaning or breaks a required gate. For each finding:

```text
<path>:<line> — <severity: critical | high | medium | low>: <one-line defect>
  Failure: <the concrete input/state → the wrong result or broken invariant>
  Fix: <the specific change>
```

Findings first, then open questions or assumptions, then a one-line verdict: **block**, **approve
with nits**, or **approve**, and one line: `Verification evidence: seen … / missing …`. If you
found nothing, state what you tried to break so the "no findings" is credible. Be blunt; do not
soften a real defect to be polite, and do not invent findings to look thorough.
