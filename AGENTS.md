# AGENTS.md

## What this is

A Gotify-compatible gateway that forwards notifications to Prometheus Alertmanager. It implements a
small subset of Gotify's app API (`POST /message`, JSON and form), authenticates each request with
an app token, maps the message to a firing alert and posts it to Alertmanager's `/api/v2/alerts`,
with bounded retries on transient errors and upstream `429`/`5xx`. No users, no UI, no message
history. A Rust workspace (edition 2024, toolchain pinned in `rust-toolchain.toml`) since 2.0;
1.x was written in Go, and `docs/migration.md` lists every behaviour that changed since. Go 1.x is
history, not an authority. The README is the user-facing contract: endpoints, token sources,
configuration keys and the field-to-label and extras-to-annotation mapping.

## Common commands

Build / test / lint use Make wrappers around `cargo`, workspace-wide and `--locked`:

```bash
make verify               # rust-build (unstamped), rust-fmt-check, rust-clippy, rust-test and rust-doc
make rust-test            # cargo test --workspace: unit, black-box and meta-tests
make rust-clippy          # clippy over every target and feature, warnings as errors
make rust-fmt             # cargo fmt --all (rust-fmt-check only checks)
make rust-doc             # cargo doc, warnings as errors
make rust-run             # run the gateway with ARGS (default: --config examples/gotilert.yaml)
make rust-deny            # cargo-deny: advisories, licences, bans and sources (network required)
make audit-deps           # cargo-deny advisories only (network required)
make rust-deny-offline    # cargo-deny: licences, bans and sources, offline (after cargo fetch --locked)
make check                # pre-commit on all files: the local gate; CI spreads its hooks over pre-commit-all, rust and audit
make check-stage          # pre-commit on the staging area only
make rust-release-dist    # the static musl release binaries and dist/checksums.txt (pinned zig and cargo-zigbuild)
make image-build-test     # the prebuilt image from dist/, then scripts/image-test.sh on it (needs a dhi.io login)
make docker-build         # the image's default target, which compiles the binary itself
make docker-run           # run the image locally, read-only, with CONFIG_FILE mounted at /etc/gotilert/config.yaml
```

`make rust-release-dist` needs the pinned zig and cargo-zigbuild on PATH: `make
rust-zigbuild-install` puts them in `target/zigbuild-tools/bin`.

Single test:

```bash
cargo test --lib server::tests::a_query_token_is_never_logged -- --nocapture
cargo test --test gateway
cargo test -p meta --test dockerfiles
```

`make check` lints the Dockerfile with droast (Dockerfile Roast), which pre-commit builds from
source at its pinned rev. Its required ShellCheck bridge runs the `shellcheck` on PATH, so install
ShellCheck locally at the release CI's `setup-shellcheck` steps pin; `meta/tests/toolchain.rs`
keeps that pin equal to the shellcheck-py hook's.

The Makefile pulls shared snippets from `leinardi/make-common@v1` into `.mk/` on first run,
`rust.mk` (the `rust-*` targets and `verify-rust`), `rust-release.mk` (the static release
binaries) and `image.mk` (the prebuilt image and its tests) among them; the Makefile sets their
knobs (`RUST_STAMP_PREFIX`, `RUST_RUN_BIN`, and with `:=` the release's zig, cargo-zigbuild and
`rust-std` pins and digests, triples, shipped platforms and output directory, which
`meta/tests/toolchain.rs` checks against their copies). To refresh: `make mk-common-update`.
Project targets live in the local `.mk/*.mk` files listed in `MK_LOCAL_FILES` (`docker-run.mk`,
`audit-deps.mk`, `verify.mk`), never as recipes in the Makefile.

## Layout

Two workspace members, listed explicitly in the root `Cargo.toml`, both under the one
`[workspace.lints]` set:

- the root package, `gotilert` (`src/`, `tests/`): the shipped binary.
  - `src/main.rs`, `src/run.rs`, `src/cli.rs` — the flags (clap: `--config`, `--healthcheck`,
    the 1.x flags refused by name), the startup order and the shutdown budget, on service-kit's
    runtime and lazy shutdown signal; `src/healthcheck.rs` is `--healthcheck` (the image is
    distroless: there is no shell or curl a `HEALTHCHECK` could run instead).
  - `src/config/` — the YAML file and the `GOTILERT_` environment overlay (config-layer), the
    walker that turns them into a draft, the cross-key rules and the secret files, and the
    problem and effective-configuration log lines.
  - `src/server.rs`, `src/server/` — the axum router on service-kit's HTTP server: `/message`
    (authentication first, then the bounded body, then the parse; `message.rs`), `/healthz`,
    `/readyz`, `/metrics`, the Gotify error body, the request log and the bind.
  - `src/gotify/` — the `POST /message` body (JSON and form) and the well-known `extras` →
    annotation mapping; `src/alert.rs` — a message as an alert (labels, annotations, window).
  - `src/alertmanager/` — the client: auth, TLS (system roots plus `ca_file`, or no
    verification), the bounded retry schedule and the `/-/ready` probe; `src/forward.rs` ties
    a message to one forward and its metrics and log line.
  - `src/metrics.rs` — the counters, the request histogram, `gotilert_build_info` and the
    `process_*` collector on prometheus-client (OpenMetrics text); `src/logger.rs`,
    `src/version.rs` — the logger and the build stamps (`service_kit::buildinfo!`).
  - `src/test_support/` — the in-process fake Alertmanager (raw TCP) and throwaway TLS
    certificates; `tests/gateway.rs` runs the built binary against the same fake.
- `meta/` — the meta-tests, which check the repository rather than the gateway by running
  repo-meta's checks with this repository's parameters: the toolchain pins and the whole-tree
  hooks (`toolchain.rs`), the Dockerfile's frontend, stages, posture and build context
  (`dockerfiles.rs`), no gate flag that passes on nothing (`vacuous_flags.rs`), which CI jobs a
  change may skip and the release's gate on CI (`ci_gates.rs`), the release's split between the
  build and the one job that publishes (`release.rs`), the workspace lints, the rust-common pins
  and boundary.
- `deployments/docker/` — the Dockerfile (`dhi.io` bases pinned by tag, deliberately not by
  digest: dhi.io rebuilds its tags too often; the `# syntax` frontend by digest; two targets on one
  `base` stage: `runtime`, the default, whose build stage cross-compiles a static musl binary with
  cargo-zigbuild, and `prebuilt`, which COPYs the release binary from the `dist` build context),
  its `Dockerfile.dockerignore` (the context is the repository root), the image test's
  `config.yaml` and a compose example.
- `.github/workflows/` — `ci.yaml` (`changes`, which decides from `.github/ci-changes.rules` what a
  change can affect; `pre-commit-all`, `rust`, `audit`, `static-binaries`, `image`,
  `conventional-commits` and the `ci-result` aggregator; the reviewdog jobs on pull requests),
  `release.yaml` (`dependabot`, `guard`, `ci-green`, `audit`, `build`, `release`;
  [`docs/internal/release.md`](docs/internal/release.md)), `scheduled-scan.yaml`,
  `ai-review.yaml` and `pre-commit-warmup.yaml`. Shared steps come from
  [gh-composite-actions](https://github.com/leinardi/gh-composite-actions), pinned by SHA;
  `ai-review.yaml`, which reviews every pull request, calls
  [ai-code-review](https://github.com/leinardi/ai-code-review) at `@v1` instead.
  `.trivyignore.yaml` holds the scans' accepted findings.
- `docs/` — `migration.md` (1.x to 2.0) for users; `internal/release.md` (how a release is cut
  and recovered, and what CI proves for it), `internal/rust-port.md` (the port's decisions, test
  mapping and deliberate differences) and `internal/history/`.
- `.license-headers.conf` — which files carry the licence header and its text, for make-common's
  `check-license-headers` hook.
- `.ai-code-review.yaml` — the settings of the automatic pull request reviewer.
- `scripts/` — `image-test.sh` (the image tests in three tiers: CI's full amd64 and reduced arm64
  suites, and the release's smoke test), the make-common bootstrap and the
  Claude Code `rustfmt` hook (`scripts/hooks/rustfmt-on-edit.sh`, wired in `.claude/settings.json`).

### Shared code: rust-common

The generic code is [leinardi/rust-common](https://github.com/leinardi/rust-common)'s, a git
dependency pinned by the release tag in `[workspace.dependencies]`: config-layer (the YAML and
environment layers), tracing-setup (the logger's subscriber), clock (the `Clock` trait),
service-kit (the runtime, the signals, the stamps, the HTTP server, the `process_*` collector),
testenv-core and repo-meta (the meta-tests' checks). `make rust-pin-bump TAG=vX.Y.Z` moves the
pin and the line in `docs/internal/rust-port.md`, and checks that only rust-common moved in
`Cargo.lock`.

- A fix to shared code lands in rust-common first; this repository then moves its pin.
- A crate whose types cross rust-common's API comes through rust-common's re-export, never a
  declaration of its own: prometheus-client as `service_kit::prometheus_client`.
  `meta/tests/rust_common_boundary.rs` holds each to one package.

### Generated or vendored: never hand-edit

- `.mk/{docker,help,image,password,pre-commit,rust,rust-release}.mk` (the Makefile's
  `MK_COMMON_FILES`), `.mk/.mk-common-version` and `scripts/bootstrap-mk-common.sh`: fetched from
  make-common; refresh them with `make mk-common-update`, and port a change upstream.
- `tests/testdata/**`: golden files (the metrics inventory).

## Invariants

The full list, with what counts as a finding, is in `.agents/skills/adversarial-review/SKILL.md`.
The ones to keep in mind while writing code:

- **Every `/message` is authenticated.** A missing or unknown token is rejected before the body is
  read, parsed or forwarded; tokens are secrets and never logged, nor is any configuration value
  a problem line could carry.
- **The README is the contract.** Endpoints, token sources, configuration keys, and the label and
  annotation names an alert carries change together with the README (and `docs/migration.md`
  when they differ from 1.x); Alertmanager routes and dashboards key on them.
- **Every message is its own alert.** The `gotilert_id` label makes each `POST /message` a distinct
  alert; Alertmanager deduplicates by labels, so removing it silently merges notifications.
- **Bounded forwarding.** Retries are bounded and backed off, each attempt under
  `attempt_timeout` and the whole forward under `timeout`; the request body has a size cap and a
  read deadline; nothing waits on Alertmanager or a client without a timeout.
- **Bounded metrics.** Request metrics are labelled by route and a closed set of methods, never by
  the raw path or by a token.
- **The configuration fails closed.** Unknown keys, nulls and invalid values are refused at
  startup (exit 1), every problem reported at once by key and source, never by value.
- **Only `changes` decides a skip, and it fails closed.** Beside the event-based skips
  (`conventional-commits` and the reviewdog jobs run on pull requests only), a CI job may be skipped
  only when the changed paths of the checked-out merge commit cannot affect it, as decided by
  gh-composite-actions' `ci-changes` with the base commit's `.github/ci-changes.rules` (ci.yaml's
  `changes` job). It fails closed: a path no rule matches, a diff it cannot establish, a change of
  the rules themselves, or a missing or malformed decision runs everything, and `ci-result` accepts
  a skip only on an explicit lowercase `false` from `changes`. Pushes to `main` and manual
  dispatches skip nothing but the advisories (`audit`), which the release's own `audit` job and the
  weekly scan run. `image` also waits for `static-binaries` to succeed. A path given a `none` rule
  must be one no build, test or image job reads, and a new top-level file needs a rule.
- **The clock is injected; nothing is spawned or written.** `clippy.toml` bans the wall-clock
  reads, `Command::new` and file writes; a test that needs one carries an
  `#[expect(clippy::disallowed_methods, reason = "...")]`. One read passes clippy and is just as
  wrong: `jiff::ZonedDateTime::now`, which the ban names by a type jiff does not have
  (`jiff::Zoned`).

## Conventions worth knowing

- The version strings come from `GOTILERT_VERSION`, `_COMMIT` and `_DATE` at compile time
  (`src/version.rs`); unset, they read `dev`, `none` and `unknown`. `make rust-dist` and
  `make rust-run` set them from git, the release binaries from rust.mk's `GIT_VERSION`,
  `GIT_COMMIT` and `BUILD_DATE`, and the Dockerfile's build stage from its `VERSION`, `COMMIT`
  and `DATE` arguments, which also fill the image labels. The binary has no `--version`: it logs
  them in its startup line and exports them as `gotilert_build_info`.
- Lints are silenced only with `#[expect(lint, reason = "...")]`: `allow_attributes` is denied,
  the reason is mandatory, and an `#[expect]` that stops firing fails the build. A new
  `# shellcheck disable=` or `# droast ignore=` explains why the fix does not apply here, not
  which rule fired; droast also requires its `reason="..."`.
- A test ported from 1.x carries its Go provenance (`/// Go: TestX`) as a doc comment, which the
  test mapping in `docs/internal/rust-port.md` follows; new tests do not need one.

## Licence headers

Every Rust and shell source, Dockerfile, Makefile and repo-local `.mk` snippet carries the MIT
header, with the year of the file's first commit (`.license-headers.conf`, read by make-common's
always-run `check-license-headers` hook). The make-common files are exempt: they carry make-common's
own.

## Validation matrix

Run before considering an edit done. `make check` applies to every row.

| You edited | Run |
| --- | --- |
| `**/*.rs`, `Cargo.toml`, `Cargo.lock`, `clippy.toml`, `rustfmt.toml`, `rust-toolchain.toml` | `make verify` |
| `Cargo.toml`, `Cargo.lock`, `deny.toml`, a rust-common `tag` bump | `make rust-deny` (network) |
| `deployments/docker/**`, `droast.toml`, `scripts/image-test.sh`, the Makefile's `RUST_RELEASE_*` settings | `cargo test -p meta --test dockerfiles --test toolchain`; `make rust-release-dist`, then `make image-build-test`, and with QEMU `make image-build-test IMAGE_PLATFORM=linux/arm64 IMAGE_TEST_TIER=reduced`; `make docker-build` (all need a `dhi.io` login); keep `docs/internal/release.md#what-ci-proves` true |
| `.github/workflows/**`, `.github/dependabot.yml` | `pre-commit run actionlint --all-files`, `cargo test -p meta`; for `release.yaml`, keep `docs/internal/release.md` in step |
| `.pre-commit-config.yaml`, `Makefile`, `.mk/**` | `cargo test -p meta --test toolchain --test vacuous_flags --test ci_gates`, `make help` |
| `.license-headers.conf` | `pre-commit run check-license-headers --all-files`, and see a file without the header fail it |
| `.github/ci-changes.rules` | `cargo test -p meta --test ci_gates`; keep the skip invariant above and `docs/internal/release.md#required-checks` true |
| `scripts/hooks/rustfmt-on-edit.sh` | shellcheck (in `make check`); run it once by editing a `.rs` file in Claude Code |
| `meta/**` | `cargo test -p meta`; break the guarded thing once and see the test fail |
| `**/*.md` | `pre-commit run lychee --all-files` and `pre-commit run markdownlint-cli2 --files <file>`; prose wraps at 100 columns |

## Project skills

Skills live in `.agents/skills/` (symlinked as `.claude/skills`). Load them before the work, not
after review:

- `adversarial-review` — for any review request ("review my diff", "is this ready to merge").

## Pull request reviews

[ai-code-review](https://github.com/leinardi/ai-code-review) reviews every pull request with Claude
(`.github/workflows/ai-review.yaml`, settings in `.ai-code-review.yaml`; the versions on `main`
count). The App `leinardi-ai-review-public` posts the results. It replaces CodeRabbit: do not comment
`@coderabbitai` any more.

- **It starts by itself** when a pull request is opened, marked ready or pushed to. Comment `/review`,
  with nothing else in the comment, to get a review again or after a failed one. Every review uses the
  maintainer's Claude plan, so push finished work, not every small step.
- **One comment is the summary**, edited after each round: the result, the open findings and a prompt
  with all of them. New findings on the diff also get inline comments. Older reviews are hidden.
- **Check each finding against the code.** Fix it, or answer in its conversation why it does not hold:
  the next round reads the answer. Conversations about fixed findings are resolved automatically.
- **The required check `ai-code-review (main)`** is green when nothing blocks the merge, yellow while
  there is no result, and red for blocking findings or a failed review; its text gives the reason.
- **Approvals:** the App approves the maintainer's pull requests when nothing blocks them. It never
  approves those of bots, such as Dependabot, or from forks: they get the comment, the check and,
  where something blocks, a request for changes, and the maintainer decides. A fork's pull request
  needs a `/review` from the maintainer for each commit.
- A push makes the approval outdated, and a pull request has to be up to date with `main`: update it
  once, right before the merge.

## Commit messages

All commits MUST be Conventional Commits 1.0.0 **with a scope**:
`<type>(<scope>)[!]: <description>`, optional blank-line body and footers. Enforced by the
`conventional-pre-commit` `commit-msg` hook (`--force-scope`) and by the `conventional-commits` CI
job. Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`, `chore`, `style`,
`revert`. Breaking changes use `!` before `:` or a `BREAKING CHANGE:` footer. Release notes are not
built from these messages: `gh release create --generate-notes` lists the merged pull requests by
title. Examples: `fix(alertmanager): retry on 503`, `feat(gotify): map the click URL extra`.

Release versions are derived by `svu` from the commits since the last tag, so a wrong type ships a
wrong version:

| Release | Commit | Example |
| --- | --- | --- |
| major | any type with `!` before the colon, or a `BREAKING CHANGE:` footer | `feat(config)!: rename the apps key` |
| minor | `feat` | `feat(gotify): map the click URL extra` |
| patch | `fix` | `fix(alertmanager): retry on 503` |
| none | everything else: `perf`, `refactor`, `build`, `ci`, `chore`, `docs`, `style`, `test`, `revert` | `perf(server): ...` |

The highest bump among the commits wins; with only "none" commits since the last tag, a release with
no version fails with "nothing to bump".

**Pick the type by whether the change should ship, not by what kind of change it is.** Anything that
changes the shipped binary or image and that users should receive is `fix` (or `feat`), even when it
is a performance improvement, a refactor or a revert. Use `perf`, `refactor`, `style` and `revert`
only when the commit is deliberately not meant to trigger a release on its own. A `revert` of a
shipped `feat` or `fix` is itself a `fix`. `svu` matches `feat`/`fix` anywhere in the subject (e.g.
`prefix:` counts as `fix:`), so avoid a word ending in `feat` or `fix` directly before a colon in
other subjects. PRs land as merge commits, so every commit counts, not just the PR title. See
[`docs/internal/release.md`](docs/internal/release.md).
