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
//! No gate carries a flag that makes it pass on nothing: the Makefile and its fragments, the
//! pre-commit configuration and every YAML file under .github. The Rust port of
//! `test/toolchain/vacuous_flags_test.go`, adapted from swarm-device-access's: its flags, the Rust
//! ones included, and its reviewed exceptions. The exceptions are SSE's
//! form: the exact fragment is removed from the line before the flags are matched, so a second
//! `|| true` on an allowed line is still caught, where the Go test lets the whole line through.
//! The flags and the scan are `repo_meta::vacuous`'s (extracted from this file).

use std::sync::LazyLock;

use repo_meta::vacuous::{AllowedFragment, Hit, VacuousFlags};
use repo_meta::yaml;
use repo_meta::{Problem, report};

/// The flags none of the files that define gates may carry, outside [`ALLOWED_FRAGMENTS`]: the
/// core set and the Rust one (a test run that only compiles, lints capped or allowed wholesale,
/// tests skipped by name, a workspace member left out of a workspace-wide command, and a clippy
/// run without `-D warnings`). A cargo call is cargo itself or make's `$(CARGO)`.
static FLAGS: LazyLock<VacuousFlags> = LazyLock::new(|| VacuousFlags::core().with_rust());

/// The exact pieces, each in one file, that look like a gate passing on nothing and are not; the
/// reason says why.
const ALLOWED_FRAGMENTS: [AllowedFragment<'static>; 3] = [
    AllowedFragment {
        file: ".github/workflows/release.yaml",
        fragment: r#"{ grep -E "$RELEASE_TAG_REGEX" || true; }"#,
        reason: "grep exits 1 when no tag matches the release pattern, and no release tag is a \
                 result the release workflow handles after the pipe",
    },
    // pre-commit-all restores the rust job's Rust cache and never saves it, so one job writes it.
    AllowedFragment {
        file: ".github/workflows/ci.yaml",
        fragment: "save-if: false",
        reason: "a restore-only Rust cache",
    },
    // A recovery that reuses a published image scans it again, but cannot change it: its findings
    // are reported as a warning by the step after, not a failure of the publish.
    AllowedFragment {
        file: ".github/workflows/release.yaml",
        fragment: "continue-on-error: true # findings in an image already published are warnings",
        reason: "the scan of a reused, already published image",
    },
];

/// The flags on `content`'s lines, after removing the fragments allowed in `file`; `used` records
/// which allowlist entries matched.
fn vacuous_hits(file: &str, content: &str, used: &mut [bool; ALLOWED_FRAGMENTS.len()]) -> Vec<Hit> {
    FLAGS.hits(file, content, &ALLOWED_FRAGMENTS, used)
}

/// The hits on one sample line, in a file no exception covers.
fn sample_hits(sample: &str) -> Vec<Hit> {
    vacuous_hits("Makefile", sample, &mut [false; ALLOWED_FRAGMENTS.len()])
}

/// The files that define gates, with their text: the Makefile and its fragments, the pre-commit
/// configuration and every YAML file under .github, the workflows included.
fn gate_files() -> Vec<(String, String)> {
    let repo = meta::repo();
    let fragments = repo.files_under(".mk", &[".mk"]);
    assert!(
        !fragments.is_empty(),
        "no make fragments found under .mk/; the scan would check nothing"
    );
    let workflows = repo.files_under(".github", &[".yaml", ".yml"]);
    assert!(
        !workflows.is_empty(),
        "no YAML found under .github; the checks would see nothing"
    );
    let mut files = vec!["Makefile".to_owned(), ".pre-commit-config.yaml".to_owned()];
    files.extend(fragments);
    files.extend(workflows);
    repo.read_all(&files)
}

/// Go: `TestNoVacuousFlags`. Scans [`gate_files`]. An exception that matches nothing is reported
/// too.
#[test]
fn no_vacuous_flags() {
    let problems = FLAGS.problems(&gate_files(), &ALLOWED_FRAGMENTS);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The negative control on the real files: CI's test step made to pass on failure, in a copy of
/// ci.yaml read through [`gate_files`], is the one problem, at its file and line.
#[test]
fn a_vacuous_flag_in_a_real_gate_file_is_refused() {
    let file = ".github/workflows/ci.yaml";
    let step = "        run: cargo test --workspace --locked\n";
    let mut files = gate_files();
    let (_, content) = files
        .iter_mut()
        .find(|(path, _)| path == file)
        .unwrap_or_else(|| panic!("{file} is not a gate file"));
    let at = content
        .find(step)
        .unwrap_or_else(|| panic!("{file} has no {step:?}"));
    let line = content[..at].matches('\n').count() + 1;
    content.replace_range(at..at + step.len(), &step.replace('\n', " || true\n"));
    let problems = FLAGS.problems(&files, &ALLOWED_FRAGMENTS);
    assert_eq!(problems.len(), 1, "{}", report(&problems));
    assert_eq!(
        problems[0].location,
        format!("{file}:{line}"),
        "{}",
        report(&problems)
    );
}

const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";
/// The condition of a recovery that reuses a published image, which the one step that may
/// continue on error carries.
const REUSE_CONDITION: &str = "steps.mode.outputs.mode == 'reuse'";

/// The top-level `&&` terms of `expression`: split outside parentheses and quotes, so a term
/// inside a negated or parenthesised group is not one.
fn top_level_conjuncts(expression: &str) -> Vec<&str> {
    let mut terms = Vec::new();
    let (mut depth, mut quoted, mut start) = (0_i32, false, 0);
    for (at, character) in expression.char_indices() {
        match character {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            '&' if !quoted && depth == 0 && expression[at..].starts_with("&&") && at >= start => {
                terms.push(expression[start..at].trim());
                start = at + 2;
            }
            _ => {}
        }
    }
    terms.push(expression[start..].trim());
    terms
}

/// Whether the step condition `condition` holds only on a reuse: [`REUSE_CONDITION`] is one of
/// its top-level `&&` terms (not one inside a group, which a `!` could negate), and it has no
/// `||`, which could run the scan on a fresh build as well.
fn implies_reuse(condition: &str) -> bool {
    let expression = condition.trim();
    let expression = expression
        .strip_prefix("${{")
        .and_then(|inner| inner.strip_suffix("}}"))
        .unwrap_or(expression);
    !expression.contains("||") && top_level_conjuncts(expression).contains(&REUSE_CONDITION)
}

/// What is wrong with the `continue-on-error` directives of the release workflow `content`: the
/// allowed fragment is excused anywhere in the file by the line scan, so here each one must sit on
/// a trivy-gate scan of the reused image (an id `reuse-scan-*`, under a condition that implies
/// [`REUSE_CONDITION`]: one of its `&&` terms, with no `||` anywhere), never on a job or on a scan
/// that gates a release.
fn continue_on_error_problems(content: &str) -> Vec<Problem> {
    let document = match yaml::parse(RELEASE_WORKFLOW, content) {
        Ok(document) => document,
        Err(problem) => return vec![problem],
    };
    let Some(jobs) = document["jobs"].as_object() else {
        return vec![Problem::at(RELEASE_WORKFLOW, "has no jobs")];
    };
    let mut problems = Vec::new();
    let mut reused = 0;
    for (name, job) in jobs {
        if job.get("continue-on-error").is_some() {
            problems.push(Problem::at(
                RELEASE_WORKFLOW,
                format!("job {name} continues on error"),
            ));
        }
        for step in job["steps"].as_array().into_iter().flatten() {
            if step.get("continue-on-error").is_none() {
                continue;
            }
            let text = |key: &str| step[key].as_str().unwrap_or_default().to_owned();
            if text("id").starts_with("reuse-scan-")
                && implies_reuse(&text("if"))
                && text("uses").contains("/trivy-gate@")
            {
                reused += 1;
            } else {
                problems.push(Problem::at(
                    RELEASE_WORKFLOW,
                    format!(
                        "step {:?} of job {name} continues on error; only the scans of a reused \
                         image may",
                        text("name")
                    ),
                ));
            }
        }
    }
    if reused == 0 {
        problems.push(Problem::at(
            RELEASE_WORKFLOW,
            "no scan of a reused image continues on error; the check would pass on nothing",
        ));
    }
    problems
}

/// The release's one allowed `continue-on-error` is on the scans of a reused image only.
#[test]
fn only_the_reused_image_scans_continue_on_error() {
    let problems = continue_on_error_problems(&meta::repo().read(RELEASE_WORKFLOW));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The negative control, on a copy of the real release.yaml: the allowed directive moved from a
/// reused-image scan onto the scan that gates the tag passes the line scan, and is refused here.
#[test]
fn continue_on_error_on_a_required_scan_is_refused() {
    let content = meta::repo().read(RELEASE_WORKFLOW);
    let directive = format!("        {}\n", ALLOWED_FRAGMENTS[2].fragment);
    let required = "      - name: Scan the linux/amd64 image\n";
    assert!(content.contains(&directive), "{directive:?} is gone");
    assert!(content.contains(required), "{required:?} is gone");
    let moved = content.replacen(&directive, "", 1).replacen(
        required,
        &format!("{required}{directive}"),
        1,
    );
    assert!(
        FLAGS
            .problems(
                &[(RELEASE_WORKFLOW.to_owned(), moved.clone())],
                &ALLOWED_FRAGMENTS
            )
            .iter()
            .all(|problem| problem.message.contains("matches nothing")),
        "the line scan already refuses the moved directive"
    );
    let problems = continue_on_error_problems(&moved);
    assert_eq!(problems.len(), 1, "{}", report(&problems));
    assert!(
        problems[0].message.contains("Scan the linux/amd64 image"),
        "{}",
        report(&problems)
    );
}

/// The negative control, on a copy of the real release.yaml: a reused-image scan whose condition
/// also runs it on a fresh build still names the reuse, and is refused.
#[test]
fn a_reuse_scan_that_also_runs_on_a_build_is_refused() {
    let content = meta::repo().read(RELEASE_WORKFLOW);
    let condition = "        if: ${{ !inputs.dry_run && steps.mode.outputs.mode == 'reuse' }}\n";
    let scan = "        id: reuse-scan-amd64\n";
    let at = content
        .find(scan)
        .unwrap_or_else(|| panic!("{scan:?} is gone"));
    assert!(
        content[at + scan.len()..].starts_with(condition),
        "{condition:?} no longer follows {scan:?}"
    );
    let mut broken = content.clone();
    broken.replace_range(
        at + scan.len()..at + scan.len() + condition.len(),
        "        if: ${{ steps.mode.outputs.build == 'true' || steps.mode.outputs.mode == 'reuse' }}\n",
    );
    let problems = continue_on_error_problems(&broken);
    assert_eq!(problems.len(), 1, "{}", report(&problems));
    assert!(
        problems[0]
            .message
            .contains("Scan the reused linux/amd64 image"),
        "{}",
        report(&problems)
    );
    assert!(!implies_reuse("steps.mode.outputs.mode != 'reuse'"));
    assert!(!implies_reuse(
        "${{ !(true && steps.mode.outputs.mode == 'reuse' && true) }}"
    ));
    assert!(implies_reuse(&condition.trim().replacen("if: ", "", 1)));
}

/// The negative control, on a copy of the real release.yaml: a reused-image scan whose condition
/// names the reuse only inside a negated group, which holds on every fresh build, is refused.
#[test]
fn a_reuse_scan_under_a_negated_reuse_is_refused() {
    let content = meta::repo().read(RELEASE_WORKFLOW);
    let condition = "        if: ${{ !inputs.dry_run && steps.mode.outputs.mode == 'reuse' }}\n";
    let scan = "        id: reuse-scan-amd64\n";
    let at = content
        .find(scan)
        .unwrap_or_else(|| panic!("{scan:?} is gone"))
        + scan.len();
    assert!(
        content[at..].starts_with(condition),
        "{condition:?} no longer follows {scan:?}"
    );
    let mut broken = content.clone();
    broken.replace_range(
        at..at + condition.len(),
        "        if: ${{ !(true && steps.mode.outputs.mode == 'reuse' && true) }}\n",
    );
    assert_ne!(broken, content, "the edit changed nothing");
    let problems = continue_on_error_problems(&broken);
    assert_eq!(problems.len(), 1, "{}", report(&problems));
    assert!(
        problems[0]
            .message
            .contains("Scan the reused linux/amd64 image"),
        "{}",
        report(&problems)
    );
}

/// Go: `TestVacuousFlagsAreRecognized`, the negative control: each flag, written as a gate would
/// carry it, is found; a clippy gate that denies warnings and a hook's or step's label are not;
/// and an exception covers only its own fragment in its own file.
#[test]
fn vacuous_flags_are_recognized() {
    for sample in [
        "\tgo vet ./... || true",
        "\tgo vet ./... ||:",
        "\tgo vet ./... || exit 0",
        "\t-go vet ./...",
        "\t@-go vet ./...",
        ".IGNORE: go-test",
        "\t$(MAKE) -i go-test",
        "\t$(MAKE) --ignore-errors go-test",
        "        continue-on-error: true",
        "    if: false",
        "    if: ${{ false }}",
        "    if: 'false'",
        "    if: \"${{ false }}\"",
        "\tcargo test --workspace --locked --no-run",
        "        run: cargo clippy --workspace -- --cap-lints warn",
        "\tcargo clippy --workspace -- -A warnings",
        "\tcargo clippy --workspace -- --allow=warnings",
        "        entry: cargo test --workspace --locked -- --skip slow",
        "\tcargo test --workspace --exclude meta --locked",
        "\t$(CARGO) test --workspace --locked --no-run",
        "        run: cargo clippy --workspace --all-targets --locked",
        "\t$(CARGO) clippy --workspace --all-targets --all-features --locked",
        "        entry: cargo clippy --workspace --all-targets --locked",
    ] {
        assert!(
            !sample_hits(sample).is_empty(),
            "no vacuous flag found in {sample:?}"
        );
    }

    for sample in [
        "\t$(CARGO) clippy --workspace --all-targets --all-features --locked -- -D warnings",
        "        entry: cargo clippy --workspace --all-targets --locked -- --deny=warnings",
        "        name: cargo clippy",
        "      - name: Lint with clippy",
        "        entry: cargo test --locked -p meta --test docs",
    ] {
        let hits = sample_hits(sample);
        assert!(hits.is_empty(), "{sample:?} was flagged: {hits:?}");
    }

    let release = ".github/workflows/release.yaml";
    let allowed = r#"            { grep -E "$RELEASE_TAG_REGEX" || true; } | sort -V | tail -n1"#;
    let mut used = [false; ALLOWED_FRAGMENTS.len()];
    let hits = vacuous_hits(release, allowed, &mut used);
    assert!(
        hits.is_empty() && used[0],
        "the allowed fragment was flagged or not recorded: {hits:?}"
    );

    let extended = format!("{allowed} || true");
    let reuse_scan =
        "        continue-on-error: true # findings in an image already published are warnings";
    for (file, sample) in [
        (".github/workflows/ci.yaml", allowed),
        (release, extended.as_str()),
        (".github/workflows/ci.yaml", reuse_scan),
        (release, "        continue-on-error: true"),
        (release, "          save-if: false"),
    ] {
        assert!(
            !vacuous_hits(file, sample, &mut [false; ALLOWED_FRAGMENTS.len()]).is_empty(),
            "{file}: {sample:?} passed through the allowlist"
        );
    }
}

/// Go: `TestVacuousHitNumbering`. A hit names its line, so a failure is actionable.
#[test]
fn vacuous_hit_numbering() {
    let hits = sample_hits("all:\n\tgo vet ./...\n\tgo test ./... || true\n");
    assert!(
        hits.len() == 1 && hits[0].line == 3,
        "want one hit on line 3, got {hits:?}"
    );
}

/// Negative control: an exception that matches no line is a problem, so it cannot outlive the
/// shell it excuses.
#[test]
fn an_unused_exception_is_refused() {
    let problems = FLAGS.problems(
        &[(
            ".github/workflows/release.yaml".to_owned(),
            "jobs: {}\n".to_owned(),
        )],
        &ALLOWED_FRAGMENTS,
    );
    assert_eq!(problems.len(), ALLOWED_FRAGMENTS.len(), "{problems:?}");
    assert!(
        problems
            .iter()
            .all(|problem| problem.message.contains("matches nothing")),
        "{problems:?}"
    );
}
