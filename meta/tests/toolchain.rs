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

//! The repository's tooling pins: every version written in more than one file is one value (the
//! Rust line and the image's release, zig, cargo-zigbuild, their archive digests and `ShellCheck`),
//! and Trivy is never pinned (no flag making a gate pass on nothing is `vacuous_flags.rs`'s). The
//! check is `repo_meta::toolchain::one_value` over this repository's pin sources; the negative
//! controls run it on altered copies of the real files and on samples. The whole-tree pre-commit
//! hooks are pinned to run on every commit.
//!
//! The Makefile is the one record of the zig, cargo-zigbuild and `rust-std` pins and their archive
//! digests (make-common's `rust-release.mk` reads them): the Dockerfile's build stage carries
//! copies of the versions and digests, checked against it. CI and the release pass the versions
//! and the `x86_64` archive digests (the ones a runner downloads) to gh-composite-actions'
//! setup-zigbuild, each written out and checked against it too.

use repo_meta::toolchain::{
    PinSource, PinValue, make_value, one_value, rust_release, toolchain_targets,
};
use repo_meta::yaml::{self, Value};
use repo_meta::{Problem, report};

/// Runs make in the repository without the flags of a parent make or commit hook.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs make to read the pins it records"
)]
fn make() -> std::process::Command {
    let mut command = std::process::Command::new("make");
    command
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .arg("--no-print-directory")
        .env_remove("MAKEFLAGS")
        .env_remove("GNUMAKEFLAGS")
        .env_remove("MFLAGS")
        .env_remove("MAKEOVERRIDES");
    command
}

/// Every `RUST_RELEASE_*` setting of the Makefile is `:=`, so an environment variable of the same
/// name cannot change the shipped bytes, while a command-line assignment (the release's
/// `RUST_RELEASE_PLATFORMS`, say) still wins.
#[test]
fn release_settings_ignore_environment_but_keep_command_line_overrides() {
    let makefile = meta::repo().read(RELEASE_PINS);
    let settings = release_settings(&makefile);
    assert!(
        settings.len() >= 13,
        "{RELEASE_PINS} sets only {settings:?}"
    );
    let problems = operator_problems(&settings);
    assert!(problems.is_empty(), "{}", report(&problems));
    for (name, _) in settings {
        let name = name.as_str();
        let print = format!("--eval=print-release-setting: ; @printf '%s' '$({name})'");
        let baseline = make()
            .arg(&print)
            .arg("print-release-setting")
            .output()
            .unwrap_or_else(|error| panic!("cannot run make: {error}"));
        assert!(baseline.status.success(), "{name}: {baseline:?}");
        assert!(!baseline.stdout.is_empty(), "{name} is empty");
        for (arguments, expected) in [
            (Vec::new(), baseline.stdout.as_slice()),
            (vec![format!("{name}=override")], b"override".as_slice()),
        ] {
            let output = make()
                .arg(&print)
                .arg("print-release-setting")
                .args(arguments)
                .env(name, "environment-override")
                .output()
                .unwrap_or_else(|error| panic!("cannot run make: {error}"));
            assert!(output.status.success(), "{name}: {output:?}");
            assert_eq!(output.stdout, expected, "{name}");
        }
    }
}

/// Every `RUST_RELEASE_*` assignment of the Makefile `content`, whatever its operator: (name,
/// operator).
fn release_settings(content: &str) -> Vec<(String, String)> {
    let assignment = repo_meta::pattern(
        r"(?m)^(?:(?:export|override)[ \t]+)*(RUST_RELEASE_[A-Za-z0-9_.\-]+)[ \t]*(:::=|::=|:=|\?=|\+=|!=|=)",
    );
    assignment
        .captures_iter(content)
        .map(|captures| (captures[1].to_owned(), captures[2].to_owned()))
        .collect()
}

/// Each release setting not assigned with `:=`, which an environment variable could change.
fn operator_problems(settings: &[(String, String)]) -> Vec<Problem> {
    settings
        .iter()
        .filter(|(_, operator)| operator != ":=")
        .map(|(name, operator)| {
            Problem::at(
                RELEASE_PINS,
                format!("{name} is set with {operator}, want :="),
            )
        })
        .collect()
}

/// The negative control: a release setting of the real Makefile assigned with `?=` or `=` is
/// still read, and refused.
#[test]
fn a_release_setting_not_set_with_colon_equals_is_refused() {
    let makefile = meta::repo().read(RELEASE_PINS);
    for operator in ["?=", "=", "+="] {
        let broken = edited(
            &makefile,
            "RUST_RELEASE_ZIG_VERSION := ",
            &format!("RUST_RELEASE_ZIG_VERSION {operator} "),
        );
        let settings = release_settings(&broken);
        assert_eq!(
            settings.len(),
            release_settings(&makefile).len(),
            "{operator}"
        );
        let problems = operator_problems(&settings);
        assert_eq!(problems.len(), 1, "{operator}: {}", report(&problems));
    }
}

const DOCKERFILE: &str = "deployments/docker/Dockerfile";
const RELEASE_PINS: &str = "Makefile";
const RUST_TOOLCHAIN: &str = "rust-toolchain.toml";
const PRE_COMMIT: &str = ".pre-commit-config.yaml";
const CI_WORKFLOW: &str = ".github/workflows/ci.yaml";
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";
const SCHEDULED_SCAN: &str = ".github/workflows/scheduled-scan.yaml";

/// The `X.Y` line of the release in the `dhi.io/rust` tag of a `FROM`.
const IMAGE_TAG_LINE: &str = r"(?mi)^[ \t]*FROM[ \t]+(?:--\S+[ \t]+)*dhi\.io/rust:(\d+\.\d+)\.\d+-";
const ZIG_DOCKERFILE: &str = r"(?m)^ARG ZIG_VERSION=(\S+)$";
/// gh-composite-actions' setup-zigbuild, whose `zig-version` and `cargo-zigbuild-version` inputs CI
/// and the release set.
const SETUP_ZIGBUILD: &str = "leinardi/gh-composite-actions/setup-zigbuild";
const ZIGBUILD_DOCKERFILE: &str = r"(?m)^ARG CARGO_ZIGBUILD_VERSION=(\S+)$";
/// shellcheck-py adds a fourth component of its own (v0.11.0.1), so only the first three count.
const SHELLCHECK_HOOK: &str =
    r"repo: https://github\.com/shellcheck-py/shellcheck-py\s+rev:\s*v?(\d+\.\d+\.\d+)(?:\.\d+)?";
/// gh-composite-actions' setup-shellcheck, whose `version` input every CI step sets.
const SETUP_SHELLCHECK: &str = "leinardi/gh-composite-actions/setup-shellcheck";
/// A Trivy version written down anywhere under .github: trivy-gate's `trivy-version` input, a
/// `TRIVY_VERSION`, or a setup-trivy step of its own.
const TRIVY_PIN: &str = r"(?m)trivy-version:|TRIVY_VERSION|aquasecurity/setup-trivy";

/// The cargo-zigbuild archives' build hosts in the Makefile and the Dockerfile, with the
/// Dockerfile's `case` arm that names each: (target, arm text before the digest).
const ZIGBUILD_ARMS: [(&str, &str); 2] = [
    (
        "x86_64-unknown-linux-musl",
        "zigbuild_asset=x86_64-unknown-linux-musl; zigbuild_sha256=",
    ),
    (
        "aarch64-unknown-linux-gnu",
        "zigbuild_asset=aarch64-unknown-linux-gnu; zigbuild_sha256=",
    ),
];
/// The cargo-zigbuild archive setup-zigbuild downloads on the `x86_64` runners.
const ZIGBUILD_RUNNER: &str = "x86_64-unknown-linux-musl";
/// The musl standard libraries' targets, likewise.
const STD_ARMS: [(&str, &str); 2] = [
    (
        "x86_64-unknown-linux-musl",
        "triple=x86_64-unknown-linux-musl; std_sha256=",
    ),
    (
        "aarch64-unknown-linux-musl",
        "triple=aarch64-unknown-linux-musl; std_sha256=",
    ),
];

/// Every YAML file under .github, with its text; none is a failure, since the scans would check
/// nothing.
fn github_yaml() -> Vec<(String, String)> {
    let repo = meta::repo();
    let files = repo.files_under(".github", &[".yaml", ".yml"]);
    assert!(
        !files.is_empty(),
        "no YAML files under .github; the scan would check nothing"
    );
    repo.read_all(&files)
}

/// `content` with its first `from` replaced by `to`; `from` must be there, so an edit cannot
/// silently change nothing.
fn edited(content: &str, from: &str, to: &str) -> String {
    assert!(content.contains(from), "{from:?} is gone");
    assert_ne!(from, to, "the edit changes nothing");
    content.replacen(from, to, 1)
}

/// What the pin checks read of a file: `edit` applied to its path and its content.
type Edit<'edit> = &'edit dyn Fn(&str, String) -> String;

/// A source of `pattern` in `file`, whose content `edit` has applied.
fn source(edit: Edit, file: &str, pattern: &str) -> PinSource {
    PinSource::new(file, &edit(file, meta::repo().read(file)), pattern)
}

/// The same file for a preset source.
fn read(edit: Edit, file: &str) -> String {
    edit(file, meta::repo().read(file))
}

/// The whole `input` of every setup-zigbuild step in `file` (whose content `edit` has applied),
/// read from its parsed `with:`; a file with no such step, or a step without the input, is a
/// problem.
fn zigbuild_inputs(edit: Edit, file: &str, input: &str) -> (Vec<PinValue>, Vec<Problem>) {
    let document = match yaml::parse(file, &read(edit, file)) {
        Ok(document) => document,
        Err(problem) => return (Vec::new(), vec![problem]),
    };
    let steps: Vec<_> = yaml::action_steps(file, &document)
        .into_iter()
        .filter(|step| step.action == SETUP_ZIGBUILD)
        .collect();
    if steps.is_empty() {
        return (
            Vec::new(),
            vec![Problem::at(file, format!("has no {SETUP_ZIGBUILD} step"))],
        );
    }
    let mut values = Vec::new();
    let mut problems = Vec::new();
    for step in steps {
        match step.with.get(input) {
            Some(value) => values.push(PinValue::new(value, file)),
            None => problems.push(Problem::at(
                file,
                format!("a {SETUP_ZIGBUILD} step sets no {input}"),
            )),
        }
    }
    (values, problems)
}

/// The `version` input of every setup-shellcheck step in CI, read from its parsed `with:`
/// whatever the order of its inputs, without its `v`; a file with no such step, or a step without
/// the input, is a problem.
fn shellcheck_versions(edit: Edit) -> (Vec<PinValue>, Vec<Problem>) {
    let document = match yaml::parse(CI_WORKFLOW, &read(edit, CI_WORKFLOW)) {
        Ok(document) => document,
        Err(problem) => return (Vec::new(), vec![problem]),
    };
    let steps: Vec<_> = yaml::action_steps(CI_WORKFLOW, &document)
        .into_iter()
        .filter(|step| step.action == SETUP_SHELLCHECK)
        .collect();
    if steps.is_empty() {
        return (
            Vec::new(),
            vec![Problem::at(
                CI_WORKFLOW,
                format!("has no {SETUP_SHELLCHECK} step"),
            )],
        );
    }
    let mut values = Vec::new();
    let mut problems = Vec::new();
    for step in steps {
        match step.with.get("version") {
            Some(version) => match version.strip_prefix('v') {
                Some(release) => values.push(PinValue::new(release, CI_WORKFLOW)),
                None => problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!(
                        "a {SETUP_SHELLCHECK} step sets version {version}, want vMAJOR.MINOR.PATCH"
                    ),
                )),
            },
            None => problems.push(Problem::at(
                CI_WORKFLOW,
                format!("a {SETUP_SHELLCHECK} step sets no version"),
            )),
        }
    }
    (values, problems)
}

/// One value of `what` across `sources` and the setup-zigbuild `input` of CI and the release, if
/// any.
fn with_zigbuild_inputs(
    edit: Edit,
    what: &str,
    sources: &[PinSource],
    input: Option<&str>,
) -> Vec<Problem> {
    let mut values = Vec::new();
    let mut problems = Vec::new();
    if let Some(input) = input {
        for file in [CI_WORKFLOW, RELEASE_WORKFLOW] {
            let (found, missing) = zigbuild_inputs(edit, file, input);
            values.extend(found);
            problems.extend(missing);
        }
    }
    problems.extend(one_value(what, sources, &values));
    problems
}

/// A release setting of the Makefile: `NAME := value`.
fn release_pin(edit: Edit, name: &str) -> PinSource {
    source(
        edit,
        RELEASE_PINS,
        &format!(r"(?m)^{}\s*:=\s*(\S+)\s*$", name.replace('.', r"\.")),
    )
}

/// Every pin the repository writes in more than one file, each one value: the Rust line
/// (rust-toolchain.toml, Cargo's `rust-version`, the image's tag), the exact Rust release
/// (rust-toolchain.toml's channel, the image's tag and `ARG RUST_VERSION`, the release the musl
/// standard libraries are downloaded for in the Dockerfile and the Makefile), zig, cargo-zigbuild,
/// each archive digest (the Makefile's and the Dockerfile's) and `ShellCheck`. `edit` is applied to the content of each file read.
fn pin_problems(edit: Edit) -> Vec<Problem> {
    let dockerfile = read(edit, DOCKERFILE);
    let mut problems = one_value(
        "the Rust line",
        &[
            PinSource::rust_channel_line(RUST_TOOLCHAIN, &read(edit, RUST_TOOLCHAIN)),
            PinSource::rust_version_line("Cargo.toml", &read(edit, "Cargo.toml")),
            PinSource::new(DOCKERFILE, &dockerfile, IMAGE_TAG_LINE),
        ],
        &[],
    );
    problems.extend(one_value(
        "the Rust release",
        &[
            PinSource::rust_channel(RUST_TOOLCHAIN, &read(edit, RUST_TOOLCHAIN)),
            PinSource::rust_image_tag(DOCKERFILE, &dockerfile),
            PinSource::rust_version_arg(DOCKERFILE, &dockerfile),
            release_pin(edit, "RUST_RELEASE_RUST_STD_VERSION"),
        ],
        &[],
    ));
    problems.extend(with_zigbuild_inputs(
        edit,
        "zig",
        &[
            release_pin(edit, "RUST_RELEASE_ZIG_VERSION"),
            source(edit, DOCKERFILE, ZIG_DOCKERFILE),
        ],
        Some("zig-version"),
    ));
    problems.extend(with_zigbuild_inputs(
        edit,
        "cargo-zigbuild",
        &[
            release_pin(edit, "RUST_RELEASE_CARGO_ZIGBUILD_VERSION"),
            source(edit, DOCKERFILE, ZIGBUILD_DOCKERFILE),
        ],
        Some("cargo-zigbuild-version"),
    ));
    // setup-zigbuild downloads the x86_64 archives, so its digests are those.
    for (arch, input) in [("x86_64", Some("zig-sha256")), ("aarch64", None)] {
        problems.extend(with_zigbuild_inputs(
            edit,
            &format!("the zig {arch} digest"),
            &[
                release_pin(edit, &format!("RUST_RELEASE_ZIG_SHA256_{arch}")),
                PinSource::new(
                    DOCKERFILE,
                    &dockerfile,
                    &format!("zig_arch={arch}; zig_sha256=([0-9a-f]{{64}})"),
                ),
            ],
            input,
        ));
    }
    for (target, arm) in ZIGBUILD_ARMS {
        problems.extend(with_zigbuild_inputs(
            edit,
            &format!("the cargo-zigbuild digest for {target}"),
            &[
                release_pin(
                    edit,
                    &format!("RUST_RELEASE_CARGO_ZIGBUILD_SHA256_{target}"),
                ),
                PinSource::new(DOCKERFILE, &dockerfile, &format!("{arm}([0-9a-f]{{64}})")),
            ],
            (target == ZIGBUILD_RUNNER).then_some("cargo-zigbuild-sha256"),
        ));
    }
    for (target, arm) in STD_ARMS {
        problems.extend(one_value(
            &format!("the rust-std digest for {target}"),
            &[
                release_pin(edit, &format!("RUST_RELEASE_RUST_STD_SHA256_{target}")),
                PinSource::new(DOCKERFILE, &dockerfile, &format!("{arm}([0-9a-f]{{64}})")),
            ],
            &[],
        ));
    }
    let (shellcheck, missing) = shellcheck_versions(edit);
    problems.extend(missing);
    problems.extend(one_value(
        "ShellCheck",
        &[source(edit, PRE_COMMIT, SHELLCHECK_HOOK)],
        &shellcheck,
    ));
    problems
}

/// The pins hold: rust-toolchain.toml pins an exact release and the MSRV in Cargo.toml and the
/// image's tag are its line; that release, the image's tag, `ARG RUST_VERSION` and the Makefile's
/// `rust-std` are one release; CI's and the release's binaries and the image's build stage are
/// built with the same zig and cargo-zigbuild, from the same archives; and the `ShellCheck` CI installs is the release the shellcheck-py hook wraps.
#[test]
fn pins_are_one_value() {
    let problems = pin_problems(&|_, content| content);
    assert!(problems.is_empty(), "{}", report(&problems));
    rust_release(RUST_TOOLCHAIN, &meta::repo().read(RUST_TOOLCHAIN))
        .unwrap_or_else(|problem| panic!("{problem}"));
}

/// Each of `targets` whose `rust-std` digest the Makefile `pins` does not assign as 64 hex
/// digits; a commented-out or empty assignment is none.
fn rust_std_digest_problems(pins: &str, targets: &[String]) -> Vec<Problem> {
    let digest = repo_meta::pattern("^[0-9a-f]{64}$");
    targets
        .iter()
        .filter(|target| {
            !make_value(pins, &format!("RUST_RELEASE_RUST_STD_SHA256_{target}"))
                .is_some_and(|value| digest.is_match(&value))
        })
        .map(|target| {
            Problem::at(
                RELEASE_PINS,
                format!("records no 64-hex-digit rust-std digest for {target}"),
            )
        })
        .collect()
}

/// Every target rust-toolchain.toml installs has a `rust-std` digest in the Makefile.
#[test]
fn every_toolchain_target_has_a_rust_std_digest() {
    let pins = meta::repo().read(RELEASE_PINS);
    let targets = toolchain_targets(&meta::repo().read(RUST_TOOLCHAIN));
    assert!(!targets.is_empty(), "{RUST_TOOLCHAIN} names no target");
    let problems = rust_std_digest_problems(&pins, &targets);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The negative control, on copies of the real Makefile: an empty digest, one commented out, and a
/// target no digest is recorded for, whose name a comment carries.
#[test]
fn a_missing_rust_std_digest_is_refused() {
    let pins = meta::repo().read(RELEASE_PINS);
    let targets = toolchain_targets(&meta::repo().read(RUST_TOOLCHAIN));
    let target = targets
        .first()
        .unwrap_or_else(|| panic!("{RUST_TOOLCHAIN} names no target"));
    let name = format!("RUST_RELEASE_RUST_STD_SHA256_{target}");
    let value = make_value(&pins, &name).unwrap_or_else(|| panic!("no {name}"));
    let assignment = format!("{name} := {value}");
    let extra = "riscv64gc-unknown-linux-musl".to_owned();
    let mut more_targets = targets.clone();
    more_targets.push(extra.clone());
    for (case, pins, targets) in [
        (
            "empty",
            edited(&pins, &assignment, &format!("{name} :=")),
            targets.clone(),
        ),
        (
            "commented out",
            edited(&pins, &assignment, &format!("# {assignment}")),
            targets.clone(),
        ),
        (
            "a target with only a comment",
            format!("{pins}# RUST_RELEASE_RUST_STD_SHA256_{extra} := {value}\n"),
            more_targets.clone(),
        ),
    ] {
        let problems = rust_std_digest_problems(&pins, &targets);
        assert_eq!(problems.len(), 1, "{case}: {}", report(&problems));
    }
}

/// One negative control: `from` replaced by `to` in `file` breaks `want` problems.
type Refusal = (&'static str, &'static str, String, String, usize);

/// Each edit of the real files is refused with the problems it breaks.
fn assert_refused(refusals: Vec<Refusal>) {
    for (name, file, from, to, want) in refusals {
        let problems = pin_problems(&|path, content| {
            if path == file {
                edited(&content, &from, &to)
            } else {
                content
            }
        });
        assert_eq!(problems.len(), want, "{name}: {}", report(&problems));
    }
}

/// The negative control of the Rust pins, on the real files: another line or release, or a source
/// that no longer writes the pin.
#[test]
fn rust_pin_rules_refuse_each_edit() {
    let release = rust_release(RUST_TOOLCHAIN, &meta::repo().read(RUST_TOOLCHAIN))
        .unwrap_or_else(|problem| panic!("{problem}"));
    let line = release
        .rsplit_once('.')
        .map_or(release.as_str(), |(line, _)| line);
    let other_line = format!("{line}0");
    let other_patch = if release.ends_with(".99") {
        format!("{line}.98")
    } else {
        format!("{line}.99")
    };
    let channel = format!("channel = \"{release}\"");
    let msrv = format!("rust-version = \"{line}\"");
    let image_tag = format!("dhi.io/rust:{release}-");
    let argument = format!("ARG RUST_VERSION={release}");

    assert_refused(vec![
        (
            "a toolchain of another line",
            RUST_TOOLCHAIN,
            channel.clone(),
            format!("channel = \"{other_line}.1\""),
            2,
        ),
        (
            "a toolchain of another patch",
            RUST_TOOLCHAIN,
            channel.clone(),
            format!("channel = \"{other_patch}\""),
            1,
        ),
        (
            "a channel that is not a release",
            RUST_TOOLCHAIN,
            channel,
            "channel = \"stable\"".to_owned(),
            2,
        ),
        (
            "an MSRV of another line",
            "Cargo.toml",
            msrv,
            format!("rust-version = \"{other_line}\""),
            1,
        ),
        (
            "an image of another line",
            DOCKERFILE,
            image_tag,
            format!("dhi.io/rust:{other_line}.1-"),
            2,
        ),
        (
            "standard libraries of another patch",
            DOCKERFILE,
            argument,
            format!("ARG RUST_VERSION={other_patch}"),
            1,
        ),
        (
            "the Makefile's rust-std of another patch",
            RELEASE_PINS,
            format!("RUST_RELEASE_RUST_STD_VERSION := {release}"),
            format!("RUST_RELEASE_RUST_STD_VERSION := {other_patch}"),
            1,
        ),
    ]);
}

/// The negative control of the tool pins, on the real files: a second version, or a source that no
/// longer writes the pin.
#[test]
fn tool_pin_rules_refuse_each_edit() {
    let makefile = meta::repo().read(RELEASE_PINS);
    let digest = makefile
        .lines()
        .find_map(|line| {
            line.strip_prefix("RUST_RELEASE_RUST_STD_SHA256_x86_64-unknown-linux-musl := ")
        })
        .unwrap_or_else(|| panic!("{RELEASE_PINS} records no x86_64 rust-std digest"));
    assert_refused(vec![
        (
            "zig in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_ZIG_VERSION := ".to_owned(),
            "RUST_RELEASE_ZIG_VERSION := 9".to_owned(),
            1,
        ),
        (
            "zig",
            DOCKERFILE,
            "ARG ZIG_VERSION=".to_owned(),
            "ARG ZIG_VERSION=9".to_owned(),
            1,
        ),
        (
            "zig in CI",
            CI_WORKFLOW,
            "zig-version:".to_owned(),
            "zig-version-gone:".to_owned(),
            1,
        ),
        (
            "zig in the release",
            RELEASE_WORKFLOW,
            "zig-version: ".to_owned(),
            "zig-version: 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_CARGO_ZIGBUILD_VERSION := ".to_owned(),
            "RUST_RELEASE_CARGO_ZIGBUILD_VERSION := 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in CI",
            CI_WORKFLOW,
            "cargo-zigbuild-version: ".to_owned(),
            "cargo-zigbuild-version: 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in the release",
            RELEASE_WORKFLOW,
            "cargo-zigbuild-version:".to_owned(),
            "cargo-zigbuild-version-gone:".to_owned(),
            1,
        ),
        (
            "a zig digest in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_ZIG_SHA256_aarch64 := ".to_owned(),
            "RUST_RELEASE_ZIG_SHA256_aarch64 := 0".to_owned(),
            1,
        ),
        (
            "a cargo-zigbuild digest the Dockerfile no longer writes",
            DOCKERFILE,
            "zigbuild_sha256=".to_owned(),
            "zigbuild_digest=".to_owned(),
            1,
        ),
        (
            "a rust-std digest in the Makefile",
            RELEASE_PINS,
            digest.to_owned(),
            format!(
                "{}{}",
                &digest[..63],
                if digest.ends_with('0') { '1' } else { '0' }
            ),
            1,
        ),
        (
            "a rust-std digest the Dockerfile no longer writes",
            DOCKERFILE,
            "std_sha256=".to_owned(),
            "std_digest=".to_owned(),
            1,
        ),
        (
            "ShellCheck",
            CI_WORKFLOW,
            "version: v0.".to_owned(),
            "version: v9.0.".to_owned(),
            1,
        ),
    ]);
}

/// The (job, step index) of every setup-shellcheck step of the parsed workflow `document`, in
/// document order.
fn shellcheck_steps(document: &Value) -> Vec<(String, usize)> {
    document["jobs"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(job, body)| {
            body["steps"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, step)| {
                    step["uses"]
                        .as_str()
                        .is_some_and(|uses| uses.starts_with(&format!("{SETUP_SHELLCHECK}@")))
                })
                .map(move |(at, _)| (job.clone(), at))
        })
        .collect()
}

/// A copy of the real ci.yaml with `edit` applied to the `with:` of its `nth` setup-shellcheck
/// step, through the parsed document (so a comment or the layout of the line cannot defeat it),
/// written out as JSON, which is YAML; the copy must differ from the real file and every other
/// setup-shellcheck step stay as it is.
fn shellcheck_edited(nth: usize, edit: &dyn Fn(&mut Value)) -> String {
    let original = yaml::parse(CI_WORKFLOW, &meta::repo().read(CI_WORKFLOW))
        .unwrap_or_else(|problem| panic!("{problem}"));
    let steps = shellcheck_steps(&original);
    assert!(
        steps.len() > nth,
        "{CI_WORKFLOW} has {} {SETUP_SHELLCHECK} steps",
        steps.len()
    );
    let mut document = original.clone();
    let (job, at) = &steps[nth];
    edit(&mut document["jobs"][job]["steps"][*at]["with"]);
    assert_ne!(document, original, "the edit changed nothing");
    for (other, (job, at)) in steps.iter().enumerate() {
        if other != nth {
            assert_eq!(
                document["jobs"][job]["steps"][*at], original["jobs"][job]["steps"][*at],
                "step {other} changed"
            );
        }
    }
    document.to_string()
}

/// Each edit of the real ci.yaml is exactly one problem, whose message holds `want`.
fn assert_one_ci_problem(name: &str, broken: &str, want: &str) {
    let problems = pin_problems(&|path, content| {
        if path == CI_WORKFLOW {
            broken.to_owned()
        } else {
            content
        }
    });
    assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
    assert!(
        problems[0].message.contains(want),
        "{name}: {}",
        report(&problems)
    );
}

/// The negative control of the `ShellCheck` pin, on the real ci.yaml: only the second
/// setup-shellcheck step changed to another release, with a `sha256` input beside it, is one
/// problem; so is that step without a `version`.
#[test]
fn every_shellcheck_step_is_read() {
    let sha256 = Value::String("0".repeat(64));
    assert_one_ci_problem(
        "another release, with a sha256",
        &shellcheck_edited(1, &|with| {
            with["sha256"] = sha256.clone();
            with["version"] = Value::String("v9.0.0".to_owned());
        }),
        "ShellCheck is not one value",
    );
    assert_one_ci_problem(
        "no version",
        &shellcheck_edited(1, &|with| {
            with["sha256"] = sha256.clone();
            with.as_object_mut()
                .unwrap_or_else(|| panic!("the step has no with"))
                .remove("version")
                .unwrap_or_else(|| panic!("the step sets no version"));
        }),
        "sets no version",
    );
}

/// The negative control of the version's form, on the real ci.yaml: setup-shellcheck takes
/// `vMAJOR.MINOR.PATCH`, so one step's version without its `v`, the same release, is refused.
#[test]
fn a_shellcheck_version_without_its_v_is_refused() {
    assert_one_ci_problem(
        "no v",
        &shellcheck_edited(0, &|with| {
            let version = with["version"].as_str().unwrap_or_default().to_owned();
            let release = version
                .strip_prefix('v')
                .unwrap_or_else(|| panic!("the version {version:?} has no v"));
            with["version"] = Value::String(release.to_owned());
        }),
        "want vMAJOR.MINOR.PATCH",
    );
}

/// Whether `node` or anything in it has a Trivy version key (`trivy-version`, `TRIVY_VERSION`),
/// however the key is quoted, or a step that uses setup-trivy.
fn pins_trivy(node: &Value) -> bool {
    match node {
        Value::Object(map) => map.iter().any(|(key, value)| {
            key == "trivy-version"
                || key == "TRIVY_VERSION"
                || (key == "uses"
                    && value
                        .as_str()
                        .is_some_and(|uses| uses.starts_with("aquasecurity/setup-trivy")))
                || pins_trivy(value)
        }),
        Value::Array(items) => items.iter().any(pins_trivy),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    }
}

/// The negative control of the workflow inputs, on the real files: an input that only starts with
/// the pin is another version.
#[test]
fn workflow_tool_versions_are_compared_whole() {
    let input_line = |file: &str, input: &str| {
        meta::repo()
            .read(file)
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{input}: ")))
            .unwrap_or_else(|| panic!("{file} sets no {input}"))
            .to_owned()
    };
    let zig_ci = input_line(CI_WORKFLOW, "zig-version");
    let zigbuild_release = input_line(RELEASE_WORKFLOW, "cargo-zigbuild-version");
    assert_refused(vec![
        (
            "zig in CI with a suffix",
            CI_WORKFLOW,
            format!("{zig_ci}\n"),
            format!("{zig_ci}-dev\n"),
            1,
        ),
        (
            "cargo-zigbuild in the release with a suffix",
            RELEASE_WORKFLOW,
            format!("{zigbuild_release}\n"),
            format!("{zigbuild_release}-dev\n"),
            1,
        ),
    ]);
}

/// The negative control of the setup-zigbuild digests, on the real files: another digest in one
/// workflow's step is one problem, whichever input, and so is a step that no longer sets one.
#[test]
fn workflow_zigbuild_digests_are_compared() {
    // The one `input` line of the setup-zigbuild step of `file`.
    let input_line = |file: &str, input: &str| {
        let content = meta::repo().read(file);
        let lines: Vec<&str> = content
            .lines()
            .filter(|line| line.trim_start().starts_with(&format!("{input}: ")))
            .collect();
        let [line] = lines.as_slice() else {
            panic!("{file} sets {input} {} times", lines.len())
        };
        format!("{line}\n")
    };
    // The line with its digest's last hex digit changed.
    let other = |line: &str| {
        let digest = line.trim_end();
        let last = if digest.ends_with('0') { '1' } else { '0' };
        format!("{}{last}\n", &digest[..digest.len() - 1])
    };
    let ci_zig = input_line(CI_WORKFLOW, "zig-sha256");
    let release_zigbuild = input_line(RELEASE_WORKFLOW, "cargo-zigbuild-sha256");
    for (name, file, from, to, want) in [
        (
            "another zig digest in CI",
            CI_WORKFLOW,
            ci_zig.clone(),
            other(&ci_zig),
            "the zig x86_64 digest is not one value",
        ),
        (
            "another cargo-zigbuild digest in the release",
            RELEASE_WORKFLOW,
            release_zigbuild.clone(),
            other(&release_zigbuild),
            "the cargo-zigbuild digest for x86_64-unknown-linux-musl is not one value",
        ),
        (
            "no zig digest in CI",
            CI_WORKFLOW,
            ci_zig.clone(),
            String::new(),
            "step sets no zig-sha256",
        ),
        (
            "no cargo-zigbuild digest in the release",
            RELEASE_WORKFLOW,
            release_zigbuild.clone(),
            String::new(),
            "step sets no cargo-zigbuild-sha256",
        ),
    ] {
        let problems = pin_problems(&|path, content| {
            if path == file {
                let broken = edited(&content, &from, &to);
                assert_ne!(broken, content, "{name}: the edit changed nothing");
                broken
            } else {
                content
            }
        });
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
        assert!(
            problems[0].message.contains(want),
            "{name}: {}",
            report(&problems)
        );
    }
}

/// The Trivy pins under .github, one problem per file that writes one: in its text, or among the
/// keys of its parsed YAML, so a quoted key counts too.
fn trivy_pin_problems(files: &[(String, String)]) -> Vec<Problem> {
    let pin = repo_meta::pattern(TRIVY_PIN);
    files
        .iter()
        .filter(|(file, content)| {
            pin.is_match(content)
                || yaml::parse(file, content).is_ok_and(|document| pins_trivy(&document))
        })
        .map(|(file, _)| {
            Problem::at(
                file,
                "pins Trivy: trivy-gate installs its latest release, so every scan runs the newest \
                 checks",
            )
        })
        .collect()
}

/// Trivy is never pinned: every scan is trivy-gate's, at its default `latest`, and no workflow
/// installs a Trivy of its own.
#[test]
fn trivy_is_never_pinned() {
    let problems = trivy_pin_problems(&github_yaml());
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The negative control: each way of pinning Trivy is found, in the file that writes it.
#[test]
fn trivy_pins_are_recognized() {
    for sample in [
        "        with:\n          trivy-version: 0.76.2\n",
        "env:\n  TRIVY_VERSION: v0.76.2\n",
        "      - uses: aquasecurity/setup-trivy@0000000000000000000000000000000000000000 # v0.3.1\n",
        "        with:\n          \"trivy-version\": 0.76.2\n",
        "env:\n  'TRIVY_VERSION': v0.76.2\n",
    ] {
        let problems = trivy_pin_problems(&[(SCHEDULED_SCAN.to_owned(), sample.to_owned())]);
        assert_eq!(problems.len(), 1, "{sample:?}: {}", report(&problems));
    }

    // A quoted key in a copy of the real workflow, on its amd64 scan.
    let scan = "          platform: linux/amd64\n";
    let content = meta::repo().read(SCHEDULED_SCAN);
    let pinned = edited(
        &content,
        scan,
        &format!("{scan}          \"trivy-version\": 0.76.2\n"),
    );
    let problems = trivy_pin_problems(&[(SCHEDULED_SCAN.to_owned(), pinned)]);
    assert_eq!(problems.len(), 1, "{}", report(&problems));
}

const PRE_COMMIT_CONFIG: &str = ".pre-commit-config.yaml";
/// The hooks that read the whole repository rather than the files a commit stages, so a commit
/// that touches none of their files must still run them.
const WHOLE_TREE_HOOKS: &[&str] = &["check-license-headers", "markdownlint-cli2"];

/// What is wrong with the whole-tree hooks of the pre-commit configuration `content`: each is
/// defined once, always runs, takes no file list, and is pinned to the pre-commit stage, since
/// `always_run` alone makes it eligible at commit-msg too.
fn whole_tree_problems(content: &str) -> Vec<Problem> {
    let hooks = match yaml::parse(PRE_COMMIT_CONFIG, content)
        .and_then(|document| yaml::pre_commit_hooks(PRE_COMMIT_CONFIG, &document))
    {
        Ok(hooks) => hooks,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    for &id in WHOLE_TREE_HOOKS {
        let found: Vec<&Value> = hooks
            .iter()
            .filter(|(hook_id, _)| hook_id == id)
            .map(|(_, hook)| hook)
            .collect();
        let [hook] = found.as_slice() else {
            problems.push(Problem::at(
                PRE_COMMIT_CONFIG,
                format!("hook {id} is defined {} times, want once", found.len()),
            ));
            continue;
        };
        let stages: Vec<&str> = hook["stages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if hook["always_run"].as_bool() != Some(true)
            || hook["pass_filenames"].as_bool() != Some(false)
            || stages != ["pre-commit"]
        {
            problems.push(Problem::at(
                PRE_COMMIT_CONFIG,
                format!(
                    "hook {id} has always_run {}, pass_filenames {}, stages {stages:?}; want true, \
                     false and [pre-commit]",
                    hook["always_run"], hook["pass_filenames"]
                ),
            ));
        }
    }
    problems
}

/// Go: `TestWholeTreeHooksAlwaysRun`.
#[test]
fn whole_tree_hooks_always_run() {
    let problems = whole_tree_problems(&meta::repo().read(PRE_COMMIT_CONFIG));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// A negative control of the whole-tree rule: each edit of one hook in the real configuration is
/// one problem.
#[test]
fn whole_tree_rule_refuses_each_edit() {
    let content = meta::repo().read(PRE_COMMIT_CONFIG);
    // `from` replaced by `to` in the hook `id`'s entry only.
    let edit = |id: &str, from: &str, to: &str| {
        let marker = format!("- id: {id}\n");
        let (head, tail) = content
            .split_once(&marker)
            .unwrap_or_else(|| panic!("no hook {id}"));
        let end = tail.find("- id: ").unwrap_or(tail.len());
        let (entry, rest) = tail.split_at(end);
        assert!(entry.contains(from), "{id} has no {from:?}");
        format!("{head}{marker}{}{rest}", entry.replacen(from, to, 1))
    };
    for &id in WHOLE_TREE_HOOKS {
        for (name, broken) in [
            (
                "not always run",
                edit(id, "always_run: true", "always_run: false"),
            ),
            (
                "given the staged files",
                edit(id, "pass_filenames: false", "pass_filenames: true"),
            ),
            (
                "at commit-msg too",
                edit(
                    id,
                    "stages: [pre-commit]",
                    "stages: [pre-commit, commit-msg]",
                ),
            ),
            (
                "gone",
                content.replacen(
                    &format!("- id: {id}\n"),
                    &format!("- id: {id}-renamed\n"),
                    1,
                ),
            ),
        ] {
            let problems = whole_tree_problems(&broken);
            assert_eq!(problems.len(), 1, "{id} {name}: {}", report(&problems));
        }
    }
}
