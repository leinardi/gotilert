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

//! Every CI gate is required: each job of ci.yaml that is a gate rather than an annotation is
//! needed by `ci-result`, the one required check, and `pre-commit-all` skips only the hooks a
//! needed job runs instead. Adapted from swarm-device-access's `meta/tests/ci_gates.rs`; the checks
//! are `repo_meta::ci`'s, with this workflow's jobs.

use repo_meta::ci::CiGates;
use repo_meta::yaml::{self, Value};
use repo_meta::{report, strings};

const CI_WORKFLOW: &str = ".github/workflows/ci.yaml";
const PRE_COMMIT_CONFIG: &str = ".pre-commit-config.yaml";
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";

/// `ci-result`, the one required check, needs every gate; the jobs that only post review
/// comments on a pull request are not gates, because `pre-commit-all` runs the same hooks on
/// every file. For each hook `pre-commit-all` may skip, the ci.yaml job that runs it instead: a
/// skip is only safe when that job exists and `ci-result` needs it.
const GATES: CiGates<'static> = CiGates {
    result_job: "ci-result",
    pre_commit_job: "pre-commit-all",
    annotate_only: &[
        "actionlint",
        "pre-commit-hooks",
        "markdownlint",
        "shellcheck",
        "yamllint",
    ],
    skipped_hook_runners: &[
        ("cargo-test", "rust"),
        ("cargo-deny", "rust"),
        ("cargo-fmt", "rust"),
        ("cargo-clippy", "rust"),
        ("cargo-doc", "rust"),
    ],
};

/// The gates `ci-result` must need by name, whatever jobs ci.yaml holds: [`GATES`] derives the
/// gate set from the jobs present, so a gate removed from both the jobs and `needs` would pass it.
const REQUIRED_GATES: &[&str] = &["pre-commit-all", "conventional-commits", "rust", "image"];

/// For each hook `pre-commit-all` may skip, the command its runner job must run as a line of a
/// `run` step: the hook's own entry, or the make target that wraps it.
const HOOK_COMMANDS: &[(&str, &str)] = &[
    ("cargo-test", "cargo test --workspace --locked"),
    ("cargo-deny", "make rust-deny"),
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

fn read_yaml(file: &str) -> Value {
    parse(file, &meta::repo().read(file))
}

fn hooks(file: &str, document: &Value) -> Vec<(String, Value)> {
    yaml::pre_commit_hooks(file, document).unwrap_or_else(|problem| panic!("{problem}"))
}

/// Go: `TestCIGatesAreRequired`. Every job of ci.yaml that is a gate rather than an annotation
/// is needed by `ci-result`, so a new gate (the rust job included) cannot fail without failing
/// the pull request.
#[test]
fn ci_gates_are_required() {
    let problems = GATES.result_problems(&yaml::jobs(&read_yaml(CI_WORKFLOW)));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// Go: `TestPreCommitAllSkipsOnlyHooksRunElsewhere`. `pre-commit-all` runs every hook on every
/// file except the ones in its `SKIP` list, and each of those must be a hook of the pre-commit
/// configuration run by a job `ci-result` needs; a job that skips nothing is a problem, on which
/// the check would pass having read nothing.
#[test]
fn pre_commit_all_skips_only_hooks_run_elsewhere() {
    let jobs = yaml::jobs(&read_yaml(CI_WORKFLOW));
    let hooks = hooks(PRE_COMMIT_CONFIG, &read_yaml(PRE_COMMIT_CONFIG));
    let problems = GATES.skip_problems(&jobs, &hooks);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The [`REQUIRED_GATES`] `ci-result` does not need.
fn missing_gates(workflow: &Value) -> Vec<String> {
    let jobs = yaml::jobs(workflow);
    let needs = jobs
        .get(GATES.result_job)
        .map(|result| result.needs.clone())
        .unwrap_or_default();
    REQUIRED_GATES
        .iter()
        .filter(|gate| !needs.iter().any(|need| need == *gate))
        .map(|gate| format!("{} does not need the {gate} job", GATES.result_job))
        .collect()
}

/// `ci-result` needs every required gate by name, so removing a gate's job together with its
/// `needs` entry cannot pass as a workflow with one gate fewer.
#[test]
fn ci_result_needs_every_required_gate() {
    let missing = missing_gates(&read_yaml(CI_WORKFLOW));
    assert!(missing.is_empty(), "{missing:?}");
}

/// The negative control, on a copy of the real ci.yaml with the image job and its `needs` entry
/// removed: [`GATES`] passes it, the named list does not.
#[test]
fn a_gate_removed_from_jobs_and_needs_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let jobs = workflow["jobs"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("ci.yaml has no jobs"));
    assert!(jobs.remove("image").is_some(), "ci.yaml has no image job");
    let needs = jobs["ci-result"]["needs"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("ci-result needs nothing"));
    let before = needs.len();
    needs.retain(|need| need.as_str() != Some("image"));
    assert_eq!(needs.len() + 1, before, "ci-result does not need image");
    assert!(
        GATES.result_problems(&yaml::jobs(&workflow)).is_empty(),
        "the derived gate set already refuses this copy"
    );
    assert_eq!(
        missing_gates(&workflow),
        ["ci-result does not need the image job"]
    );
}

/// Each skipped hook whose runner job (from [`GATES`]) has no `run` step with a line that is the
/// hook's command in [`HOOK_COMMANDS`]: a runner that no longer runs the hook leaves it run by
/// nothing in CI.
fn runner_problems(workflow: &Value) -> Vec<String> {
    let jobs = yaml::jobs(workflow);
    let mut problems = Vec::new();
    for &(hook, runner) in GATES.skipped_hook_runners {
        let Some(&(_, command)) = HOOK_COMMANDS.iter().find(|(name, _)| *name == hook) else {
            problems.push(format!("{hook} has no command recorded"));
            continue;
        };
        let runs = jobs.get(runner).is_some_and(|job| {
            job.steps
                .iter()
                .filter_map(|step| step["run"].as_str())
                .flat_map(str::lines)
                .any(|line| line.trim() == command)
        });
        if !runs {
            problems.push(format!("the {runner} job does not run {hook} ({command})"));
        }
    }
    problems
}

/// Every job recorded to run a hook `pre-commit-all` skips runs that hook's command.
#[test]
fn every_skipped_hook_is_run_by_its_runner() {
    let problems = runner_problems(&read_yaml(CI_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative control, on a copy of the real ci.yaml without the rust job's cargo-deny step.
#[test]
fn a_runner_without_its_hook_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let steps = workflow["jobs"]["rust"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the rust job has no steps"));
    let before = steps.len();
    steps.retain(|step| step["run"].as_str() != Some("make rust-deny"));
    assert_eq!(
        steps.len() + 1,
        before,
        "the rust job has no make rust-deny step"
    );
    assert_eq!(
        runner_problems(&workflow),
        ["the rust job does not run cargo-deny (make rust-deny)"]
    );
}

/// Go: `TestCIStructureRules`, the negative control of the two checks above.
#[test]
fn ci_structure_rules() {
    let jobs = yaml::jobs(&parse(
        "ci.yaml",
        "jobs:
  pre-commit-all:
    steps:
      - env:
          SKIP: cargo-test,cargo-machete,unknown-hook
  rust:
    steps: []
  test:
    steps: []
  markdownlint:
    steps: []
  ci-result:
    needs: [pre-commit-all, test]
",
    ));
    let hooks = hooks(
        "hooks.yaml",
        &parse(
            "hooks.yaml",
            "repos:\n  - repo: local\n    hooks:\n      - id: cargo-test\n      - id: cargo-machete\n",
        ),
    );

    // rust is a gate ci-result does not need; markdownlint only annotates.
    assert_eq!(
        strings(&GATES.result_problems(&jobs)),
        ["ci-result does not need the rust job"]
    );

    // cargo-test is run by rust, which ci-result does not need; cargo-machete is run by no
    // dedicated job; unknown-hook is not a hook at all.
    assert_eq!(
        strings(&GATES.skip_problems(&jobs, &hooks)),
        [
            "pre-commit-all skips cargo-test, run by the rust job, which ci-result does not need",
            "pre-commit-all skips cargo-machete, which no dedicated job is recorded to run",
            "pre-commit-all skips unknown-hook, which is no hook",
        ]
    );

    let without_pre_commit = yaml::jobs(&parse("ci.yaml", "jobs:\n  ci-result:\n    needs: []\n"));
    assert_eq!(
        strings(&GATES.skip_problems(&without_pre_commit, &hooks)),
        ["the CI workflow has no pre-commit-all job"]
    );
    let skips_nothing = yaml::jobs(&parse(
        "ci.yaml",
        "jobs:\n  pre-commit-all:\n    steps: []\n  ci-result:\n    needs: [pre-commit-all]\n",
    ));
    assert_eq!(
        strings(&GATES.skip_problems(&skips_nothing, &hooks)),
        ["pre-commit-all skips nothing; the check would pass on nothing"]
    );
    let without_result = yaml::jobs(&parse("ci.yaml", "jobs:\n  test:\n    steps: []\n"));
    assert_eq!(
        strings(&GATES.result_problems(&without_result)),
        ["the CI workflow has no ci-result job"]
    );
}
/// The aggregator's jq call, which its filter follows.
const AGGREGATOR_JQ: &str = "jq -r --arg event \"${EVENT}\" '";

/// The ci-result step's jq filter, read from ci.yaml: the text between `jq -r --arg event
/// "${EVENT}" '` and the closing quote, in the one `run` step that calls it.
fn aggregator_filter(workflow: &Value) -> String {
    let steps = workflow["jobs"]["ci-result"]["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("ci-result has no steps"));
    let scripts: Vec<&str> = steps
        .iter()
        .filter_map(|step| step["run"].as_str())
        .filter(|script| script.contains(AGGREGATOR_JQ))
        .collect();
    let [script] = scripts.as_slice() else {
        panic!(
            "ci-result has {} run steps with the aggregator's jq filter, want one",
            scripts.len()
        );
    };
    let start = script
        .find(AGGREGATOR_JQ)
        .unwrap_or_else(|| panic!("the ci-result step runs no jq filter"));
    let rest = &script[start..];
    let open = rest
        .find('\'')
        .unwrap_or_else(|| panic!("no opening quote"))
        + 1;
    let close = rest[open..]
        .find('\'')
        .unwrap_or_else(|| panic!("no closing quote"));
    rest[open..open + close].to_owned()
}

/// The jobs the filter reads, as `needs` would hold them: every needed job with `result`, but
/// those named in `overrides`.
fn needs(needed: &[String], overrides: &[(&str, &str)]) -> String {
    let entries: Vec<String> = needed
        .iter()
        .map(|job| {
            let result = overrides
                .iter()
                .find(|(name, _)| name == job)
                .map_or("success", |(_, result)| result);
            format!("\"{job}\": {{\"result\": \"{result}\"}}")
        })
        .collect();
    format!("{{{}}}", entries.join(", "))
}

/// The jobs the filter reports as failed, for `event` and `needs`.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the aggregator's own jq filter"
)]
fn failed(filter: &str, event: &str, needs: &str) -> String {
    use std::io::Write as _;
    let mut child = std::process::Command::new("jq")
        .args(["-r", "--arg", "event", event, filter])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("cannot run jq: {error}"));
    child
        .stdin
        .take()
        .unwrap_or_else(|| panic!("jq has no stdin"))
        .write_all(needs.as_bytes())
        .unwrap_or_else(|error| panic!("cannot write to jq: {error}"));
    let output = child
        .wait_with_output()
        .unwrap_or_else(|error| panic!("jq: {error}"));
    assert!(output.status.success(), "jq failed: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// The aggregator's own jq filter, read from ci.yaml, over a result matrix: on a push or a dispatch
/// only conventional-commits may be skipped; on a pull request nothing may; any needed job that
/// failed, was cancelled or was skipped otherwise fails the check.
#[test]
fn the_aggregator_decides_as_documented() {
    let workflow = read_yaml(CI_WORKFLOW);
    let filter = aggregator_filter(&workflow);
    let needed: Vec<String> = workflow["jobs"]["ci-result"]["needs"]
        .as_array()
        .unwrap_or_else(|| panic!("ci-result needs nothing"))
        .iter()
        .filter_map(|job| job.as_str().map(str::to_owned))
        .collect();
    assert!(needed.len() > 2, "{needed:?}");
    let commits_skipped = [("conventional-commits", "skipped")];
    for event in ["push", "workflow_dispatch"] {
        assert_eq!(
            failed(&filter, event, &needs(&needed, &commits_skipped)),
            ""
        );
    }
    assert_eq!(failed(&filter, "pull_request", &needs(&needed, &[])), "");
    assert_eq!(
        failed(&filter, "pull_request", &needs(&needed, &commits_skipped)),
        "conventional-commits: skipped"
    );
    for job in needed.iter().filter(|job| *job != "conventional-commits") {
        for result in ["failure", "cancelled", "skipped"] {
            for event in ["push", "pull_request"] {
                let overrides = [("conventional-commits", "skipped"), (job.as_str(), result)];
                let overrides = if event == "push" {
                    &overrides[..]
                } else {
                    &overrides[1..]
                };
                assert_eq!(
                    failed(&filter, event, &needs(&needed, overrides)),
                    format!("{job}: {result}"),
                    "{event}, {job} {result}"
                );
            }
        }
    }
}

/// What is wrong with the `require-ci-green` steps of `release`: each must name a workflow that
/// exists here and a job in it, the action's defaults (.github/workflows/ci.yaml, ci-result)
/// included, and that pair must be ci.yaml's ci-result, the one check that stands for every gate;
/// and there must be at least one.
fn release_gate_problems(release: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let mut gates = 0;
    for (_, job) in release["jobs"]
        .as_object()
        .unwrap_or_else(|| panic!("release.yaml has no jobs"))
    {
        for step in job["steps"].as_array().into_iter().flatten() {
            if !step["uses"]
                .as_str()
                .is_some_and(|uses| uses.contains("/require-ci-green@"))
            {
                continue;
            }
            gates += 1;
            let workflow = step["with"]["workflow"].as_str().unwrap_or(CI_WORKFLOW);
            let name = step["with"]["job"].as_str().unwrap_or(GATES.result_job);
            if workflow != CI_WORKFLOW || name != GATES.result_job {
                problems.push(format!(
                    "release.yaml requires {workflow}'s {name} job, want {CI_WORKFLOW}'s {}",
                    GATES.result_job
                ));
                continue;
            }
            if !yaml::jobs(&read_yaml(workflow)).contains_key(name) {
                problems.push(format!(
                    "release.yaml requires {workflow}'s {name} job, which does not exist"
                ));
            }
        }
    }
    if gates == 0 {
        problems.push("release.yaml has no require-ci-green step".to_owned());
    }
    problems
}

/// Every `require-ci-green` step of the release waits for ci.yaml's ci-result: a gate on a
/// workflow or job that does not exist would wait for a run that never comes, and one on another
/// job would release a commit whose other gates failed.
#[test]
fn every_release_ci_gate_is_ci_result() {
    let problems = release_gate_problems(&read_yaml(RELEASE_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative control, on copies of the real release.yaml: a gate on ci.yaml's rust job, and one
/// on a workflow that does not exist.
#[test]
fn a_release_gate_on_another_job_is_refused() {
    for (input, value, want) in [
        (
            "job",
            "rust",
            "release.yaml requires .github/workflows/ci.yaml's rust job, want \
             .github/workflows/ci.yaml's ci-result",
        ),
        (
            "workflow",
            ".github/workflows/gone.yaml",
            "release.yaml requires .github/workflows/gone.yaml's ci-result job, want \
             .github/workflows/ci.yaml's ci-result",
        ),
    ] {
        let mut release = read_yaml(RELEASE_WORKFLOW);
        let mut edited = 0;
        for (_, job) in release["jobs"]
            .as_object_mut()
            .unwrap_or_else(|| panic!("release.yaml has no jobs"))
        {
            for step in job["steps"].as_array_mut().into_iter().flatten() {
                if step["uses"]
                    .as_str()
                    .is_some_and(|uses| uses.contains("/require-ci-green@"))
                {
                    let with = step["with"]
                        .as_object_mut()
                        .unwrap_or_else(|| panic!("a require-ci-green step has no with"));
                    with.insert(input.to_owned(), Value::String(value.to_owned()));
                    edited += 1;
                }
            }
        }
        assert!(edited > 0, "release.yaml has no require-ci-green step");
        let problems = release_gate_problems(&release);
        assert_eq!(problems.len(), edited, "{input}: {problems:?}");
        assert!(
            problems.iter().all(|problem| problem == want),
            "{problems:?}"
        );
    }
}

/// A diagnostic `run` step before the aggregator's does not hide its filter.
#[test]
fn the_aggregator_filter_is_found_after_another_run_step() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let want = aggregator_filter(&workflow);
    let diagnostic = parse(
        "step.yaml",
        "name: Show the needs\nrun: echo \"${NEEDS}\"\n",
    );
    workflow["jobs"]["ci-result"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("ci-result has no steps"))
        .insert(0, diagnostic);
    assert_eq!(aggregator_filter(&workflow), want);
}
