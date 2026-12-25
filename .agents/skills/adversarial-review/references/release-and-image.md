# Release, CI and image rules

The part of the `adversarial-review` skill for a change to the workflows, the Dockerfile, the image
tests, the Makefile and its fragments, the meta-tests or a tool pin. The skill's own rules apply as
well.

## The image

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

## Release and CI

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
  A path no rule matches, a change of the rules, a diff it cannot establish, or a missing or
  malformed decision runs everything, and so does a failed `changes` job (`!cancelled()`);
  `ci-result` accepts a skip only on an explicit, lowercase `false`. `rust`, `static-binaries` and
  `image` skip only on a pull request with `code=false` (`image` also waits for `static-binaries`
  to succeed, and a failed build fails the check). A push or a dispatch skips nothing but the
  advisory `audit`, which the release's own `audit` job runs. A skip decided anywhere else, a
  condition that skips on a missing decision, rules that stop covering the `cargo-deny` hook's
  `files`, or a path under a `none` rule that the build, the tests or the image read, is a finding.
- Trivy exceptions live only in `.trivyignore.yaml`, each scoped to paths or purls with a
  `statement` saying why and an `expired_at` date. Trivy itself is never pinned (`toolchain.rs`).
- Every workflow starts at `permissions: contents: read`; a job asks for more only with a comment
  saying why. Actions, gh-composite-actions included, are pinned to a full commit SHA with the
  version in a comment (except the maintainer's own ai-code-review, at `@v1` in `ai-review.yaml`);
  images the jobs run by digest. Pins written in more than one file (Rust, zig, cargo-zigbuild,
  `rust-std` digests, ShellCheck) are one value (`meta/tests/toolchain.rs`).
