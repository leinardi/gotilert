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

//! Which CI jobs a change may skip, the gates that stand for them, and the release's own gate on
//! them: the rules that decide it (`.github/ci-changes.rules`), the wiring of `ci.yaml` to
//! gh-composite-actions' `ci-changes` and `ci-result`, and the `require-ci-green` step the publisher of
//! `release.yaml` waits for. A skip is allowed only on an explicit `false`; anything that cannot be
//! judged runs every check. The checks of the skips are `repo_meta::ci`'s, which holds their negative
//! controls; the one here shows that each reads this repository's own files. The commands that
//! replace the hooks `pre-commit-all` skips, the paths of the `cargo-deny` hook and the release's gate
//! are this repository's own checks, each with its negative controls.

use repo_meta::ci::{
    AuditSplit, ChangeRules, CiGates, CiWiring, JobSkip, Output, cache_problems, python_problems,
};
use repo_meta::yaml::{self, Value};
use repo_meta::{Problem, report, strings};

const CI: &str = ".github/workflows/ci.yaml";
const WARM_UP: &str = ".github/workflows/pre-commit-warmup.yaml";
const RELEASE: &str = ".github/workflows/release.yaml";
const RULES: &str = ".github/ci-changes.rules";
const HOOKS: &str = ".pre-commit-config.yaml";

/// The reviewdog jobs: annotation only, not needed by ci-result.
const ANNOTATE_ONLY: &[&str] = &[
    "actionlint",
    "pre-commit-hooks",
    "markdownlint",
    "shellcheck",
    "yamllint",
];

const GATES: CiGates<'static> = CiGates {
    result_job: "ci-result",
    pre_commit_job: "pre-commit-all",
    annotate_only: ANNOTATE_ONLY,
    skipped_hook_runners: &[
        ("cargo-test", "rust"),
        ("cargo-deny", "rust"),
        ("cargo-fmt", "rust"),
        ("cargo-clippy", "rust"),
        ("cargo-doc", "rust"),
    ],
};

const WIRING: CiWiring<'static> = CiWiring {
    file: CI,
    result_job: "ci-result",
    changes_job: "changes",
    annotate_only: ANNOTATE_ONLY,
    skips: &[
        JobSkip::non_pr("conventional-commits"),
        JobSkip::unneeded("rust", Output::Code),
        JobSkip::unneeded("static-binaries", Output::Code),
        // It packages the binaries of static-binaries, so it has nothing to do without them.
        JobSkip::unneeded("image", Output::Code).and("needs.static-binaries.result == 'success'"),
        JobSkip::unneeded("audit", Output::Deps),
    ],
};

const AUDIT: AuditSplit<'static> = AuditSplit {
    file: CI,
    offline_job: "rust",
    audit_job: "audit",
    audit_command: "make rust-deny",
};

/// For each hook `pre-commit-all` skips, the command its job in [`GATES`] runs instead: the hook's
/// own entry, or the make target that wraps it. cargo-deny's is the offline half; [`AUDIT`] holds
/// the advisories to the audit job.
const HOOK_COMMANDS: &[(&str, &str)] = &[
    ("cargo-test", "cargo test --workspace --locked"),
    ("cargo-deny", "make rust-deny-offline"),
    ("cargo-fmt", "cargo fmt --all --check"),
    (
        "cargo-clippy",
        "cargo clippy --workspace --all-targets --all-features --locked -- -D warnings",
    ),
    ("cargo-doc", "make rust-doc"),
];

fn parse(file: &str, content: &str) -> Value {
    yaml::parse(file, content).unwrap_or_else(|problem| panic!("{problem}"))
}

fn hooks() -> Vec<(String, Value)> {
    yaml::pre_commit_hooks(HOOKS, &parse(HOOKS, &meta::repo().read(HOOKS)))
        .unwrap_or_else(|problem| panic!("{problem}"))
}

fn rules() -> ChangeRules {
    ChangeRules::parse(RULES, &meta::repo().read(RULES))
        .unwrap_or_else(|problem| panic!("{problem}"))
}

fn steps(job: &Value) -> &[Value] {
    job["steps"].as_array().map_or(&[], Vec::as_slice)
}

/// Each hook `pre-commit-all` may skip whose job has no unconditional step whose whole script is the
/// hook's command in [`HOOK_COMMANDS`]: CI would run the hook nowhere. A line of a larger script does
/// not count, since it could sit under a shell condition. The job's own condition is [`WIRING`]'s.
fn runner_problems(ci: &Value) -> Vec<Problem> {
    GATES
        .skipped_hook_runners
        .iter()
        .filter_map(|&(hook, runner)| {
            let Some(&(_, command)) = HOOK_COMMANDS.iter().find(|(name, _)| *name == hook) else {
                return Some(Problem::at(CI, format!("{hook} has no command recorded")));
            };
            let runs = steps(&ci["jobs"][runner]).iter().any(|step| {
                step["run"].as_str().map(str::trim) == Some(command)
                    && step.get("if").is_none()
                    && step.get("continue-on-error").is_none()
            });
            (!runs).then(|| {
                Problem::at(
                    CI,
                    format!("{runner} does not run {hook} ({command}) unconditionally"),
                )
            })
        })
        .collect()
}

/// Every problem of `ci.yaml`, given its text, with the repository's other files.
fn problems(ci: &str) -> Vec<Problem> {
    let ci = parse(CI, ci);
    let warm_up = parse(WARM_UP, &meta::repo().read(WARM_UP));
    let mut problems = WIRING.problems(&ci);
    problems.extend(GATES.skip_problems(&yaml::jobs(&ci), &hooks()));
    problems.extend(runner_problems(&ci));
    problems.extend(AUDIT.problems(&ci));
    problems.extend(cache_problems(&[(CI, &ci)]));
    problems.extend(python_problems(&[(CI, &ci), (WARM_UP, &warm_up)]));
    problems
}

/// Go: `TestCIGatesAreRequired` and `TestPreCommitAllSkipsOnlyHooksRunElsewhere`.
#[test]
fn the_workflow_skips_only_on_the_decision() {
    let problems = problems(&meta::repo().read(CI));
    assert!(problems.is_empty(), "{}", report(&problems));
}

#[test]
fn every_tracked_file_has_a_rule() {
    let rules = rules();
    let problems = rules.problems(&meta::repo().tracked(&[]), &[CI]);
    assert!(problems.is_empty(), "{}", report(&problems));
    let (none, code, both): (&[Output], &[Output], &[Output]) =
        (&[], &[Output::Code], &[Output::Code, Output::Deps]);
    for (path, needed) in [
        ("docs/migration.md", none),
        ("README.md", none),
        ("src/main.rs", code),
        ("examples/gotilert.yaml", code),
        ("deployments/docker/Dockerfile", code),
        ("scripts/image-test.sh", code),
        (RELEASE, code),
        (CI, both),
        ("Cargo.lock", both),
        // A manifest is a dependency input wherever it is, a documentation directory included.
        ("docs/example/Cargo.toml", both),
    ] {
        assert_eq!(rules.outputs(path), Some(needed), "{path}");
    }
    assert_eq!(rules.outputs("something/else.txt"), None);
}

/// Every path the `cargo-deny` hook runs on is a dependency input: the audit, the only job that runs
/// the hook's advisories on a pull request, can never be skipped for a change the hook checks.
#[test]
fn every_cargo_deny_hook_path_is_a_dependency_input() {
    let hooks = hooks();
    let (_, hook) = hooks
        .iter()
        .find(|(id, _)| id == "cargo-deny")
        .unwrap_or_else(|| panic!("no cargo-deny hook"));
    let files = hook["files"]
        .as_str()
        .unwrap_or_else(|| panic!("the cargo-deny hook has no files pattern"));
    let pattern = repo_meta::pattern(files);
    let samples = [
        "Cargo.toml",
        "Cargo.lock",
        "meta/Cargo.toml",
        "meta/Cargo.lock",
        "a/b/Cargo.toml",
        "docs/example/Cargo.lock",
        "deny.toml",
    ];
    for path in samples {
        assert!(pattern.is_match(path), "{files} no longer matches {path}");
    }
    let mut paths = meta::repo().tracked(&[]);
    paths.extend(samples.map(str::to_owned));
    let rules = rules();
    for path in paths.iter().filter(|path| pattern.is_match(path)) {
        assert_eq!(
            rules.outputs(path),
            Some(&[Output::Code, Output::Deps][..]),
            "{path}"
        );
    }
}

/// Negative control: one alteration of the real workflow per check, each found for its own reason.
#[test]
fn the_checks_read_the_real_workflow() {
    let ci = meta::repo().read(CI);
    for (from, to, want) in [
        (
            "rust,static-binaries,image:code",
            "rust,static-binaries:code",
            "ci-result accepts the skips",
        ),
        (
            " && needs.static-binaries.result == 'success'",
            "",
            "image does not run if: ",
        ),
        (
            "SKIP: cargo-test,",
            "SKIP: cargo-nothing,cargo-test,",
            "skips cargo-nothing, which is no hook",
        ),
        (
            "run: cargo fmt --all --check",
            "run: test -z \"$CI\" || cargo fmt --all --check",
            "rust does not run cargo-fmt (cargo fmt --all --check) unconditionally",
        ),
        (
            "run: make rust-doc",
            "if: github.event_name == 'push'\n        run: make rust-doc",
            "rust does not run cargo-doc (make rust-doc) unconditionally",
        ),
        (
            "run: make rust-deny-offline",
            "run: make rust-deny",
            "rust reads the advisories, which only audit may",
        ),
        (
            "shared-key: ci-static",
            "shared-key: ci",
            "the Rust cache ci has more than one writer",
        ),
        (
            "python-version: \"",
            "python-version: \"9",
            "Python is not one value",
        ),
    ] {
        let altered = ci.replacen(from, to, 1);
        assert!(altered != ci, "{from:?} is gone");
        let problems = strings(&problems(&altered));
        assert!(
            problems.iter().any(|problem| problem.contains(want)),
            "{from:?} -> {to:?}: {problems:#?}"
        );
    }
}

/// The default branch, the one CI's push run must be on.
const DEFAULT_BRANCH: &str = "main";
/// The release job, which publishes: it must wait for the CI gate.
const PUBLISHER: &str = "release";

/// Whether `step` is gh-composite-actions' `require-ci-green`.
fn is_gate(step: &Value) -> bool {
    step["uses"]
        .as_str()
        .is_some_and(|uses| uses.contains("/require-ci-green@"))
}

/// Whether a `require-ci-green` `step` accepts only a push to [`DEFAULT_BRANCH`]: every entry of its
/// `accepted-events` is `push`, bare (with `default-branch` unset or that branch) or explicit
/// (`push:main`), so only CI's push run on main can stand for the commit. The input must be written
/// out: the action's default is not this repository's to rely on.
fn accepts_only_pushes_to_main(step: &Value) -> bool {
    let input = |name: &str| step["with"].get(name).map(yaml::scalar_text);
    let bare = input("default-branch").is_none_or(|branch| branch == DEFAULT_BRANCH);
    let accepted = input("accepted-events").unwrap_or_default();
    !accepted.trim().is_empty()
        && accepted
            .split_whitespace()
            .all(|entry| match entry.split_once(':') {
                None => entry == "push" && bare,
                Some((event, branch)) => event == "push" && branch == DEFAULT_BRANCH,
            })
}

/// The parts of the GitHub expression `condition` (its `${{ }}` wrapper removed) joined by
/// `operator` outside parentheses and quotes.
fn top_level<'condition>(condition: &'condition str, operator: &str) -> Vec<&'condition str> {
    let expression = condition.trim();
    let expression = expression
        .strip_prefix("${{")
        .and_then(|inner| inner.strip_suffix("}}"))
        .unwrap_or(expression);
    let mut parts = Vec::new();
    let (mut depth, mut quoted, mut start) = (0_i32, false, 0);
    for (at, character) in expression.char_indices() {
        match character {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            _ if !quoted && depth == 0 && expression[at..].starts_with(operator) && at >= start => {
                parts.push(expression[start..at].trim());
                start = at + operator.len();
            }
            _ => {}
        }
    }
    parts.push(expression[start..].trim());
    parts
}

/// What is wrong with the release's gate on CI. Each `require-ci-green` step must wait for
/// `ci.yaml`'s `ci-result`, the one check that stands for every gate (the action's defaults, when the
/// inputs are left out), on a push to main, with no condition and no tolerated failure on the step or
/// its job; and the [`PUBLISHER`] must need its job and require that job's success as a top-level `&&`
/// term of its `if`, with no top-level `||` that would let it run without. No such step is a problem.
fn release_problems(release: &Value) -> Vec<Problem> {
    let at = |message: String| Problem::at(RELEASE, message);
    let mut problems = Vec::new();
    let jobs = yaml::jobs(release);
    let needs = jobs
        .get(PUBLISHER)
        .map_or(&[][..], |job| job.needs.as_slice());
    let condition = release["jobs"][PUBLISHER]["if"]
        .as_str()
        .unwrap_or_default();
    let mut gates = 0;
    for name in jobs.keys() {
        let job = &release["jobs"][name.as_str()];
        for step in steps(job).iter().filter(|step| is_gate(step)) {
            gates += 1;
            if step.get("if").is_some() {
                problems.push(at(format!("{name}'s gate has a condition")));
            }
            if [step, job]
                .iter()
                .any(|node| node.get("continue-on-error").is_some())
            {
                problems.push(at(format!(
                    "{name}'s gate may fail without failing the run"
                )));
            }
            if !accepts_only_pushes_to_main(step) {
                problems.push(at(format!(
                    "{name}'s gate does not accept only a push to {DEFAULT_BRANCH}"
                )));
            }
            let input = |input: &str, default: &str| {
                step["with"]
                    .get(input)
                    .map_or_else(|| default.to_owned(), yaml::scalar_text)
            };
            let required = (input("workflow", CI), input("job", GATES.result_job));
            if required != (CI.to_owned(), GATES.result_job.to_owned()) {
                problems.push(at(format!(
                    "{name}'s gate requires {}'s {} job, not {CI}'s {}",
                    required.0, required.1, GATES.result_job
                )));
            }
            if !needs.contains(name) {
                problems.push(at(format!("{PUBLISHER} does not need {name}")));
            }
            let success = format!("needs.{name}.result == 'success'");
            if top_level(condition, "||").len() > 1
                || !top_level(condition, "&&").contains(&success.as_str())
            {
                problems.push(at(format!("{PUBLISHER} does not require {success}")));
            }
        }
    }
    if gates == 0 {
        problems.push(at("has no require-ci-green step".to_owned()));
    }
    problems
}

#[test]
fn the_release_waits_for_ci_result() {
    let problems = release_problems(&parse(RELEASE, &meta::repo().read(RELEASE)));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// Negative control: alterations of the real release workflow, each with the one problem it makes, or
/// none where the result is as strict.
#[test]
fn a_weakened_release_gate_is_refused() {
    let release = meta::repo().read(RELEASE);
    let uses = "      - name: Require CI green on this commit\n";
    let events = "accepted-events: push\n";
    let job = "    timeout-minutes: 70\n";
    // With the comment line before it: the build job's condition is the same.
    let success = "published.\n    if: ${{ !cancelled() && needs.guard.result == 'success' && needs.ci-green.result == 'success' }}";
    let events_problem = Some("ci-green's gate does not accept only a push to main");
    let failure_problem = Some("ci-green's gate may fail without failing the run");
    let publisher_problem = Some("release does not require needs.ci-green.result == 'success'");
    for (from, to, want) in [
        (
            events,
            "accepted-events: push\n          job: rust\n",
            Some("ci-green's gate requires .github/workflows/ci.yaml's rust job, not"),
        ),
        (
            events,
            "accepted-events: push\n          workflow: .github/workflows/gone.yaml\n",
            Some("ci-green's gate requires .github/workflows/gone.yaml's ci-result job, not"),
        ),
        (
            uses,
            "      - name: Gate\n        if: ${{ false }}\n",
            Some("ci-green's gate has a condition"),
        ),
        (
            uses,
            "      - name: Gate\n        continue-on-error: true\n",
            failure_problem,
        ),
        (
            uses,
            "      - name: Gate\n        continue-on-error: ${{ true }}\n",
            failure_problem,
        ),
        (
            job,
            "    timeout-minutes: 70\n    continue-on-error: true\n",
            failure_problem,
        ),
        (
            events,
            "accepted-events: workflow_dispatch:main\n",
            events_problem,
        ),
        (
            events,
            "accepted-events: push workflow_dispatch:main\n",
            events_problem,
        ),
        (events, "accepted-events: push:feature\n", events_problem),
        (events, "accepted-events: \" \"\n", events_problem),
        (
            events,
            "accepted-events: push\n          default-branch: develop\n",
            events_problem,
        ),
        (events, "default-branch: main\n", events_problem),
        (events, "accepted-events: push:main\n", None),
        (
            "      - ci-green\n      - build\n",
            "      - build\n",
            Some("release does not need ci-green"),
        ),
        (
            success,
            "published.\n    if: ${{ !cancelled() && needs.guard.result == 'success' }}",
            publisher_problem,
        ),
        (
            success,
            "published.\n    if: ${{ !cancelled() && needs.guard.result == 'success' && needs.ci-green.result == 'success' || github.event_name == 'push' }}",
            publisher_problem,
        ),
        (
            "/require-ci-green@",
            "/require-nothing@",
            Some("has no require-ci-green step"),
        ),
    ] {
        assert_eq!(release.matches(from).count(), 1, "{from:?}");
        let altered = release.replacen(from, to, 1);
        let problems = strings(&release_problems(&parse(RELEASE, &altered)));
        assert_eq!(problems.len(), want.iter().len(), "{to:?}: {problems:#?}");
        assert!(
            want.is_none_or(|want| problems[0].contains(want)),
            "{to:?}: {problems:#?}"
        );
    }
}
