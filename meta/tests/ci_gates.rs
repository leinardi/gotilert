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
const REQUIRED_GATES: &[&str] = &[
    "pre-commit-all",
    "conventional-commits",
    "rust",
    "static-binaries",
    "image",
];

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

/// Each skipped hook whose runner job (from [`GATES`]) has no `run` step whose whole script,
/// trimmed, is the hook's command in [`HOOK_COMMANDS`] (a line of a larger script could sit under
/// a shell condition): a runner that no longer runs the hook leaves it run by
/// nothing in CI. The runner must also run it on every event `pre-commit-all` skips it on: the
/// step carries no `if`, and the job the same `if` as `pre-commit-all` (none, today), so a
/// push-only runner cannot leave a pull request with the hook run by nothing.
fn runner_problems(workflow: &Value) -> Vec<String> {
    let jobs = &workflow["jobs"];
    let pre_commit_if = jobs[GATES.pre_commit_job].get("if");
    let mut problems = Vec::new();
    for &(hook, runner) in GATES.skipped_hook_runners {
        let Some(&(_, command)) = HOOK_COMMANDS.iter().find(|(name, _)| *name == hook) else {
            problems.push(format!("{hook} has no command recorded"));
            continue;
        };
        let job = &jobs[runner];
        let step = job["steps"].as_array().into_iter().flatten().find(|step| {
            step["run"]
                .as_str()
                .is_some_and(|run| run.trim() == command)
        });
        let Some(step) = step else {
            problems.push(format!("the {runner} job does not run {hook} ({command})"));
            continue;
        };
        if job.get("if") != pre_commit_if {
            problems.push(format!(
                "the {runner} job runs {hook} under the condition {:?}, where {} has {:?}",
                job.get("if"),
                GATES.pre_commit_job,
                pre_commit_if
            ));
        }
        if let Some(condition) = step.get("if") {
            problems.push(format!(
                "the {runner} job runs {hook} ({command}) only if {condition}"
            ));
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

/// The negative control, on a copy of the real ci.yaml: the cargo-deny command wrapped in a shell
/// condition that runs it on a push only still has the command as a line, and is refused.
#[test]
fn a_runner_with_a_wrapped_command_is_refused() {
    let original = read_yaml(CI_WORKFLOW);
    let mut workflow = original.clone();
    let step = workflow["jobs"]["rust"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the rust job has no steps"))
        .iter_mut()
        .find(|step| step["run"].as_str() == Some("make rust-deny"))
        .unwrap_or_else(|| panic!("the rust job has no make rust-deny step"));
    step["run"] = Value::String(
        "if [ \"$GITHUB_EVENT_NAME\" = push ]; then\n  make rust-deny\nfi\n".to_owned(),
    );
    assert_ne!(workflow, original, "the edit changed nothing");
    assert_eq!(
        runner_problems(&workflow),
        ["the rust job does not run cargo-deny (make rust-deny)"]
    );
}

/// The negative control, on copies of the real ci.yaml: the cargo-deny step made push-only is one
/// problem, and the whole rust job made push-only is one per hook it runs, though both still hold
/// the command.
#[test]
fn a_runner_that_skips_pull_requests_is_refused() {
    let push_only = Value::String("github.event_name == 'push'".to_owned());

    let mut workflow = read_yaml(CI_WORKFLOW);
    let steps = workflow["jobs"]["rust"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the rust job has no steps"));
    let step = steps
        .iter_mut()
        .find(|step| step["run"].as_str() == Some("make rust-deny"))
        .and_then(Value::as_object_mut)
        .unwrap_or_else(|| panic!("the rust job has no make rust-deny step"));
    assert!(step.insert("if".to_owned(), push_only.clone()).is_none());
    assert_eq!(
        runner_problems(&workflow),
        ["the rust job runs cargo-deny (make rust-deny) only if \"github.event_name == 'push'\""]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let job = workflow["jobs"]["rust"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("ci.yaml has no rust job"));
    assert!(job.insert("if".to_owned(), push_only).is_none());
    let problems = runner_problems(&workflow);
    assert_eq!(problems.len(), HOOK_COMMANDS.len(), "{problems:?}");
    assert!(
        problems
            .iter()
            .all(|problem| problem.starts_with("the rust job runs cargo-")),
        "{problems:?}"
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

/// The ci-result step's whole `run` script, read from ci.yaml: the one `run` step that calls the
/// aggregator's jq filter.
fn aggregator_script(workflow: &Value) -> String {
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
    (*script).to_owned()
}

/// The ci-result step's jq filter, read from ci.yaml: the text between `jq -r --arg event
/// "${EVENT}" '` and the closing quote, in the one `run` step that calls it.
fn aggregator_filter(workflow: &Value) -> String {
    let script = aggregator_script(workflow);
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

/// Whether the aggregator's whole `run` script, run by bash with `NEEDS` and `EVENT` as ci.yaml
/// passes them, exits 0.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the aggregator's own run script"
)]
fn aggregator_passes(script: &str, event: &str, needs: &str) -> bool {
    let output = std::process::Command::new("bash")
        .args(["-c", script])
        .env("NEEDS", needs)
        .env("EVENT", event)
        .output()
        .unwrap_or_else(|error| panic!("cannot run bash: {error}"));
    output.status.success()
}

/// What is wrong with the aggregator's exit status, over the real script of `workflow`: it must
/// pass when every needed job succeeded (and on a push with conventional-commits skipped), and
/// fail on a pull request with conventional-commits skipped and on any other needed job that
/// failed. Printing the failure is not enough: the required check reads only the exit status.
fn aggregator_exit_problems(workflow: &Value) -> Vec<String> {
    let script = aggregator_script(workflow);
    let needed: Vec<String> = workflow["jobs"]["ci-result"]["needs"]
        .as_array()
        .unwrap_or_else(|| panic!("ci-result needs nothing"))
        .iter()
        .filter_map(|job| job.as_str().map(str::to_owned))
        .collect();
    let mut cases = vec![
        ("pull_request", needs(&needed, &[]), true),
        (
            "push",
            needs(&needed, &[("conventional-commits", "skipped")]),
            true,
        ),
        (
            "pull_request",
            needs(&needed, &[("conventional-commits", "skipped")]),
            false,
        ),
    ];
    for job in needed.iter().filter(|job| *job != "conventional-commits") {
        cases.push(("push", needs(&needed, &[(job.as_str(), "failure")]), false));
        cases.push((
            "pull_request",
            needs(&needed, &[(job.as_str(), "failure")]),
            false,
        ));
    }
    cases
        .into_iter()
        .filter(|(event, needs, want)| aggregator_passes(&script, event, needs) != *want)
        .map(|(event, needs, want)| {
            let verdict = if want { "fails" } else { "passes" };
            format!("the aggregator {verdict} on {event} with {needs}")
        })
        .collect()
}

/// The aggregator's own `run` script exits 0 exactly when the needed jobs succeeded.
#[test]
fn the_aggregator_exits_as_it_decides() {
    let problems = aggregator_exit_problems(&read_yaml(CI_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative control, on a copy of the real ci.yaml whose aggregator reports the failed jobs
/// and exits 0: the jq filter is unchanged, the exit status is refused.
#[test]
fn an_aggregator_that_exits_0_on_failure_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let filter = aggregator_filter(&workflow);
    let step = workflow["jobs"]["ci-result"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("ci-result has no steps"))
        .iter_mut()
        .find(|step| {
            step["run"]
                .as_str()
                .is_some_and(|script| script.contains(AGGREGATOR_JQ))
        })
        .unwrap_or_else(|| panic!("ci-result has no aggregator step"));
    let script = step["run"].as_str().unwrap_or_default().to_owned();
    assert_eq!(script.matches("exit 1").count(), 1, "{script}");
    step["run"] = Value::String(script.replace("exit 1", "exit 0"));
    assert_eq!(aggregator_filter(&workflow), filter);
    let problems = aggregator_exit_problems(&workflow);
    assert!(!problems.is_empty(), "the copy that exits 0 passed");
    assert!(
        problems
            .iter()
            .all(|problem| problem.contains(" passes on ")),
        "{problems:?}"
    );
}

/// The gh-composite-actions commit whose `require-ci-green` defaults this file was checked against
/// (its action.yaml): `accepted-events` defaults to `push`, and a bare entry means that event on
/// `default-branch`, itself defaulting to the repository's default branch. A gate pinned at another
/// commit must set `accepted-events` explicitly until this is re-checked.
const REQUIRE_CI_GREEN_CHECKED: &str = "addc113a34e0a96ca2e08218380fdecad2fdd230";
/// The default branch, the one CI's push run must be on.
const DEFAULT_BRANCH: &str = "main";

/// Whether a `continue-on-error` value can let a failure pass: anything but absent or false.
fn tolerates_failure(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
        && value.as_str().is_none_or(|text| text.trim() != "false")
}

/// What is wrong with the run triggers a `require-ci-green` `step` accepts: the effective
/// `accepted-events` (the pinned action's default `push` when omitted) must hold only a push to
/// [`DEFAULT_BRANCH`], bare (`push`, with `default-branch` unset or that branch) or explicit
/// (`push:main`), so only CI's push run on main can stand for the commit.
fn accepted_event_problems(step: &Value) -> Vec<String> {
    let reference = step["uses"]
        .as_str()
        .and_then(|uses| uses.split_once('@'))
        .map_or("", |(_, reference)| reference);
    let accepted = &step["with"]["accepted-events"];
    let accepted = if !accepted.is_null() {
        yaml::scalar_text(accepted)
    } else if reference == REQUIRE_CI_GREEN_CHECKED {
        "push".to_owned()
    } else {
        return vec![format!(
            "release.yaml's require-ci-green@{reference} sets no accepted-events, and its \
             default was checked at {REQUIRE_CI_GREEN_CHECKED} only"
        )];
    };
    let bare_branch = &step["with"]["default-branch"];
    let bare_branch = if bare_branch.is_null() {
        DEFAULT_BRANCH.to_owned()
    } else {
        yaml::scalar_text(bare_branch)
    };
    let entries: Vec<&str> = accepted.split_whitespace().collect();
    let pushes_to_main = |entry: &&str| match entry.split_once(':') {
        None => *entry == "push" && bare_branch == DEFAULT_BRANCH,
        Some((event, branch)) => event == "push" && branch == DEFAULT_BRANCH,
    };
    if entries.is_empty() || !entries.iter().all(pushes_to_main) {
        return vec![format!(
            "release.yaml's require-ci-green accepts {accepted:?} with default-branch \
             {bare_branch:?}, want only a push to {DEFAULT_BRANCH}"
        )];
    }
    Vec::new()
}

/// What is wrong with the `require-ci-green` steps of `release`: each must name a workflow that
/// exists here and a job in it, the action's defaults (.github/workflows/ci.yaml, ci-result)
/// included, and that pair must be ci.yaml's ci-result, the one check that stands for every gate;
/// neither the step nor its job may continue on error, and the step accepts only CI's push run on
/// main; and there must be at least one.
fn release_gate_problems(release: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let mut gates = 0;
    for (name, job) in release["jobs"]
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
            if let Some(condition) = step.get("if") {
                problems.push(format!(
                    "release.yaml's require-ci-green step in {name} runs only if {condition}"
                ));
            }
            if tolerates_failure(&job["continue-on-error"]) {
                problems.push(format!(
                    "release.yaml's {name} job, which holds a require-ci-green step, has \
                     continue-on-error {}",
                    job["continue-on-error"]
                ));
            }
            if tolerates_failure(&step["continue-on-error"]) {
                problems.push(format!(
                    "release.yaml's require-ci-green step in {name} has continue-on-error {}",
                    step["continue-on-error"]
                ));
            }
            problems.extend(accepted_event_problems(step));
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

/// An edit of a `require-ci-green` step's job and of the step.
type GateEdit<'edit> = &'edit dyn Fn(&mut Value, &mut Value);

/// A copy of the real release.yaml with `edit` applied to each `require-ci-green` step and the job
/// that holds it; the copy must differ from the real file, so the edit cannot silently change
/// nothing. Returns the copy and how many steps were edited.
fn edited_gates(edit: GateEdit) -> (Value, usize) {
    let original = read_yaml(RELEASE_WORKFLOW);
    let mut release = original.clone();
    let mut edited = 0;
    for (_, job) in release["jobs"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("release.yaml has no jobs"))
    {
        let gates: Vec<usize> = job["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, step)| {
                step["uses"]
                    .as_str()
                    .is_some_and(|uses| uses.contains("/require-ci-green@"))
            })
            .map(|(at, _)| at)
            .collect();
        for at in gates {
            let mut step = job["steps"][at].take();
            edit(job, &mut step);
            job["steps"][at] = step;
            edited += 1;
        }
    }
    assert!(edited > 0, "release.yaml has no require-ci-green step");
    assert_ne!(release, original, "the edit changed nothing");
    (release, edited)
}

/// The negative control of failure tolerance, on copies of the real release.yaml: the gate step,
/// or its job, set to continue on error, as a boolean or as an expression.
#[test]
fn a_release_gate_that_tolerates_failure_is_refused() {
    let cases: [(&str, GateEdit, &str); 3] = [
        (
            "the step",
            &|_, step| step["continue-on-error"] = Value::Bool(true),
            "require-ci-green step in ci-green has continue-on-error true",
        ),
        (
            "the step, by expression",
            &|_, step| step["continue-on-error"] = Value::String("${{ true }}".to_owned()),
            "require-ci-green step in ci-green has continue-on-error",
        ),
        (
            "the job",
            &|job, _| job["continue-on-error"] = Value::Bool(true),
            "ci-green job, which holds a require-ci-green step, has continue-on-error true",
        ),
    ];
    for (name, edit, want) in cases {
        let (release, edited) = edited_gates(edit);
        let problems = release_gate_problems(&release);
        assert_eq!(problems.len(), edited, "{name}: {problems:?}");
        assert!(
            problems.iter().all(|problem| problem.contains(want)),
            "{name}: {problems:?}"
        );
    }
}

/// The negative control of a condition on the gate, on a copy of the real release.yaml: the
/// require-ci-green step skipped by its own `if` is refused, though its job and the publisher's
/// wait on that job are unchanged and still pass.
#[test]
fn a_release_gate_with_a_condition_is_refused() {
    let (release, edited) =
        edited_gates(&|_, step| step["if"] = Value::String("${{ false }}".to_owned()));
    assert!(
        publisher_problems(&release).is_empty(),
        "the publisher rule already refuses this copy"
    );
    let problems = release_gate_problems(&release);
    assert_eq!(problems.len(), edited, "{problems:?}");
    assert!(
        problems
            .iter()
            .all(|problem| problem.ends_with("runs only if \"${{ false }}\"")),
        "{problems:?}"
    );
}

/// The negative control of the accepted events, on copies of the real release.yaml: a dispatch
/// on main, a push alongside it, a push to another branch, and a bare push whose default branch is
/// another; an omitted input is the pinned action's default, push, and passes.
#[test]
fn a_release_gate_on_another_event_is_refused() {
    let accepting = |events: &'static str| {
        move |_: &mut Value, step: &mut Value| {
            step["with"]["accepted-events"] = Value::String(events.to_owned());
        }
    };
    let cases: [(&str, GateEdit, bool); 7] = [
        (
            "a dispatch on main",
            &accepting("workflow_dispatch:main"),
            false,
        ),
        (
            "a push or a dispatch",
            &accepting("push workflow_dispatch:main"),
            false,
        ),
        (
            "a push to another branch",
            &accepting("push:feature"),
            false,
        ),
        ("no event", &accepting(" "), false),
        (
            "a bare push on another default branch",
            &|_, step| step["with"]["default-branch"] = Value::String("develop".to_owned()),
            false,
        ),
        ("a push to main, explicit", &accepting("push:main"), true),
        (
            "the default",
            &|_, step| {
                step["with"]
                    .as_object_mut()
                    .unwrap_or_else(|| panic!("a require-ci-green step has no with"))
                    .remove("accepted-events")
                    .unwrap_or_else(|| panic!("a require-ci-green step sets no accepted-events"));
            },
            true,
        ),
    ];
    for (name, edit, pass) in cases {
        let (release, edited) = edited_gates(edit);
        let problems = release_gate_problems(&release);
        let want = if pass { 0 } else { edited };
        assert_eq!(problems.len(), want, "{name}: {problems:?}");
        assert!(
            problems
                .iter()
                .all(|problem| problem.contains("want only a push to main")),
            "{name}: {problems:?}"
        );
    }

    // At another commit of the action, whose default nobody checked, the omitted input is refused.
    let (release, edited) = edited_gates(&|_, step| {
        let uses = step["uses"].as_str().unwrap_or_default().to_owned();
        step["uses"] = Value::String(uses.replace(REQUIRE_CI_GREEN_CHECKED, &"0".repeat(40)));
        step["with"]
            .as_object_mut()
            .unwrap_or_else(|| panic!("a require-ci-green step has no with"))
            .remove("accepted-events");
    });
    let problems = release_gate_problems(&release);
    assert_eq!(problems.len(), edited, "another commit: {problems:?}");
    assert!(
        problems
            .iter()
            .all(|problem| problem.contains("sets no accepted-events")),
        "{problems:?}"
    );
}

/// The release job, which publishes: it must wait for the CI gate.
const PUBLISHER: &str = "release";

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

/// What is wrong with how the publishing job of `release` waits for each job that holds a
/// `require-ci-green` step: it must need that job, and its `if` must require that job's success
/// as one of its top-level `&&` terms, with no top-level `||` that would let it run without.
fn publisher_problems(release: &Value) -> Vec<String> {
    let jobs = release["jobs"]
        .as_object()
        .unwrap_or_else(|| panic!("release.yaml has no jobs"));
    let gates: Vec<&String> = jobs
        .iter()
        .filter(|(_, job)| {
            job["steps"].as_array().into_iter().flatten().any(|step| {
                step["uses"]
                    .as_str()
                    .is_some_and(|uses| uses.contains("/require-ci-green@"))
            })
        })
        .map(|(name, _)| name)
        .collect();
    let Some(publisher) = jobs.get(PUBLISHER) else {
        return vec![format!("release.yaml has no {PUBLISHER} job")];
    };
    let needs = yaml::jobs(release)
        .get(PUBLISHER)
        .map(|job| job.needs.clone())
        .unwrap_or_default();
    let condition = publisher["if"].as_str().unwrap_or_default();
    let disjuncts = top_level(condition, "||");
    let conjuncts = top_level(condition, "&&");
    let mut problems = Vec::new();
    if gates.is_empty() {
        problems.push("release.yaml has no job with a require-ci-green step".to_owned());
    }
    for gate in gates {
        if !needs.iter().any(|need| need == gate) {
            problems.push(format!("the {PUBLISHER} job does not need {gate}"));
        }
        let success = format!("needs.{gate}.result == 'success'");
        if disjuncts.len() > 1 || !conjuncts.iter().any(|term| *term == success) {
            problems.push(format!(
                "the {PUBLISHER} job's condition {condition:?} does not require {success}"
            ));
        }
    }
    problems
}

/// The release job needs ci-green and runs only when it succeeded: a publisher that no longer
/// waits for the gate would publish whatever CI said.
#[test]
fn the_publisher_waits_for_the_ci_gate() {
    let problems = publisher_problems(&read_yaml(RELEASE_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative controls, on copies of the real release.yaml whose ci-green job stays as it is:
/// the release job no longer needs it, its condition no longer requires it, and its condition
/// gains a top-level `||` that runs it without.
#[test]
fn a_publisher_disconnected_from_the_ci_gate_is_refused() {
    let success = " && needs.ci-green.result == 'success'";
    for (name, edit, want) in [
        (
            "needs",
            0,
            ["the release job does not need ci-green"].as_slice(),
        ),
        ("condition", 1, &["condition"][..]),
        ("both", 2, &["does not need ci-green", "condition"][..]),
        ("an or", 3, &["condition"][..]),
    ] {
        let mut release = read_yaml(RELEASE_WORKFLOW);
        let publisher = &mut release["jobs"][PUBLISHER];
        if edit == 0 || edit == 2 {
            let needs = publisher["needs"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("the release job needs nothing"));
            let before = needs.len();
            needs.retain(|need| need.as_str() != Some("ci-green"));
            assert_eq!(
                needs.len() + 1,
                before,
                "the release job does not need ci-green"
            );
        }
        let condition = publisher["if"].as_str().unwrap_or_default().to_owned();
        if edit == 1 || edit == 2 {
            assert!(condition.contains(success), "{condition}");
            publisher["if"] = Value::String(condition.replacen(success, "", 1));
        }
        if edit == 3 {
            assert!(condition.starts_with("${{ "), "{condition}");
            publisher["if"] =
                Value::String(condition.replacen("${{ ", "${{ github.event_name == 'push' || ", 1));
        }
        assert!(
            release["jobs"]["ci-green"].is_object(),
            "{name}: ci-green is gone"
        );
        let problems = publisher_problems(&release);
        assert_eq!(problems.len(), want.len(), "{name}: {problems:?}");
        for (problem, want) in problems.iter().zip(want) {
            assert!(problem.contains(want), "{name}: {problems:?}");
        }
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
