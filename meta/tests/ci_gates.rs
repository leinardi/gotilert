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

use std::path::Path;

use repo_meta::ci::CiGates;
use repo_meta::scratch::ScratchRepo;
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
        ("cargo-deny", "audit"),
        ("cargo-fmt", "rust"),
        ("cargo-clippy", "rust"),
        ("cargo-doc", "rust"),
    ],
};

/// The gates `ci-result` must need by name, whatever jobs ci.yaml holds: [`GATES`] derives the
/// gate set from the jobs present, so a gate removed from both the jobs and `needs` would pass it.
const REQUIRED_GATES: &[&str] = &[
    "changes",
    "pre-commit-all",
    "conventional-commits",
    "rust",
    "audit",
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

/// The audit job's condition: only a pull request or a push for which the changes job succeeded and
/// wrote `deps=false` may skip it; a manual dispatch always runs it, a missing output runs it, and
/// so does a failed changes job (`!cancelled()` replaces the implicit `success()`, which would
/// otherwise skip the audit when its classifier failed).
const DEPS_CONDITION: &str = "${{ !cancelled() && ((github.event_name != 'pull_request' \
                              && github.event_name != 'push') || needs.changes.result != 'success' \
                              || needs.changes.outputs.deps != 'false') }}";

/// The condition of the jobs a documentation-only pull request cannot affect (`rust` and
/// `static-binaries`; `image` follows `static-binaries` through its `needs`): only a pull request
/// for which the changes job wrote `code=false` skips them.
const CODE_CONDITION: &str =
    "github.event_name != 'pull_request' || needs.changes.outputs.code != 'false'";

/// The jobs [`CODE_CONDITION`] skips, directly or through their `needs`, which ci-result accepts
/// as skipped on a documentation-only pull request.
const CODE_GATES: [&str; 3] = ["rust", "static-binaries", "image"];

/// The one condition each hook runner may carry beyond `pre-commit-all`'s: the changes job's
/// decision that the change cannot affect what the hook checks. Any other condition could leave a
/// change with the hook run by nothing.
const RUNNER_CONDITIONS: &[(&str, &str)] = &[("audit", DEPS_CONDITION), ("rust", CODE_CONDITION)];

/// The script that decides, for the changes job, what a change can affect.
const CHANGES_SCRIPT: &str = "scripts/ci-changes.sh";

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
/// step carries no `if`, and the job the same `if` as `pre-commit-all` (none, today) or exactly
/// its recorded changes condition in [`RUNNER_CONDITIONS`], so a push-only runner cannot leave a
/// pull request with the hook run by nothing.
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
        let recorded = RUNNER_CONDITIONS.iter().any(|&(job_name, condition)| {
            job_name == runner && job.get("if").and_then(Value::as_str) == Some(condition)
        });
        if job.get("if") != pre_commit_if && !recorded {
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

/// The negative control, on a copy of the real ci.yaml without the audit job's cargo-deny step.
#[test]
fn a_runner_without_its_hook_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let steps = workflow["jobs"]["audit"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the audit job has no steps"));
    let before = steps.len();
    steps.retain(|step| step["run"].as_str() != Some("make rust-deny"));
    assert_eq!(
        steps.len() + 1,
        before,
        "the audit job has no make rust-deny step"
    );
    assert_eq!(
        runner_problems(&workflow),
        ["the audit job does not run cargo-deny (make rust-deny)"]
    );
}

/// The negative control, on a copy of the real ci.yaml: the cargo-deny command wrapped in a shell
/// condition that runs it on a push only still has the command as a line, and is refused.
#[test]
fn a_runner_with_a_wrapped_command_is_refused() {
    let original = read_yaml(CI_WORKFLOW);
    let mut workflow = original.clone();
    let step = workflow["jobs"]["audit"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the audit job has no steps"))
        .iter_mut()
        .find(|step| step["run"].as_str() == Some("make rust-deny"))
        .unwrap_or_else(|| panic!("the audit job has no make rust-deny step"));
    step["run"] = Value::String(
        "if [ \"$GITHUB_EVENT_NAME\" = push ]; then\n  make rust-deny\nfi\n".to_owned(),
    );
    assert_ne!(workflow, original, "the edit changed nothing");
    assert_eq!(
        runner_problems(&workflow),
        ["the audit job does not run cargo-deny (make rust-deny)"]
    );
}

/// The negative controls, on copies of the real ci.yaml: the cargo-deny step made push-only is one
/// problem; the audit job under another condition than its recorded one is one problem; and the
/// whole rust job made push-only is one per hook it runs, though all still hold the command.
#[test]
fn a_runner_that_skips_pull_requests_is_refused() {
    let push_only = Value::String("github.event_name == 'push'".to_owned());

    let mut workflow = read_yaml(CI_WORKFLOW);
    let steps = workflow["jobs"]["audit"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the audit job has no steps"));
    let step = steps
        .iter_mut()
        .find(|step| step["run"].as_str() == Some("make rust-deny"))
        .and_then(Value::as_object_mut)
        .unwrap_or_else(|| panic!("the audit job has no make rust-deny step"));
    assert!(step.insert("if".to_owned(), push_only.clone()).is_none());
    assert_eq!(
        runner_problems(&workflow),
        ["the audit job runs cargo-deny (make rust-deny) only if \"github.event_name == 'push'\""]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let job = workflow["jobs"]["audit"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("ci.yaml has no audit job"));
    let recorded = job.insert("if".to_owned(), push_only.clone());
    assert_eq!(
        recorded.as_ref().and_then(Value::as_str),
        Some(DEPS_CONDITION)
    );
    let problems = runner_problems(&workflow);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("the audit job runs cargo-deny under the condition"),
        "{problems:?}"
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let job = workflow["jobs"]["rust"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("ci.yaml has no rust job"));
    let recorded = job.insert("if".to_owned(), push_only);
    assert_eq!(
        recorded.as_ref().and_then(Value::as_str),
        Some(CODE_CONDITION)
    );
    let problems = runner_problems(&workflow);
    let rust_hooks = GATES
        .skipped_hook_runners
        .iter()
        .filter(|(_, runner)| *runner == "rust")
        .count();
    assert!(rust_hooks > 0);
    assert_eq!(problems.len(), rust_hooks, "{problems:?}");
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
const AGGREGATOR_JQ: &str =
    "jq -r --arg event \"${EVENT}\" --arg code \"${CODE}\" --arg deps \"${DEPS}\" '";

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

/// The ci-result step's jq filter, read from ci.yaml: the text after [`AGGREGATOR_JQ`] up to the
/// closing quote, in the one `run` step that calls it.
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

/// The jobs the filter reports as failed, for `event`, the changes job's `deps` and `needs`, on a
/// change that is not documentation alone (`code=true`).
fn failed(filter: &str, event: &str, deps: &str, needs: &str) -> String {
    failed_with(filter, event, "true", deps, needs)
}

/// The jobs the filter reports as failed, for `event`, the changes job's `code` and `deps`, and
/// `needs`.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the aggregator's own jq filter"
)]
fn failed_with(filter: &str, event: &str, code: &str, deps: &str, needs: &str) -> String {
    use std::io::Write as _;
    let mut child = std::process::Command::new("jq")
        .args([
            "-r", "--arg", "event", event, "--arg", "code", code, "--arg", "deps", deps, filter,
        ])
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

/// The jobs ci-result needs, read from `workflow`.
fn needed_jobs(workflow: &Value) -> Vec<String> {
    workflow["jobs"]["ci-result"]["needs"]
        .as_array()
        .unwrap_or_else(|| panic!("ci-result needs nothing"))
        .iter()
        .filter_map(|job| job.as_str().map(str::to_owned))
        .collect()
}

/// The aggregator's own jq filter, read from ci.yaml, over a result matrix: conventional-commits
/// may be skipped on a push or a dispatch only; audit may be skipped on a pull request or a push
/// only, and only when the changes job wrote exactly `deps=false` (not empty, not `FALSE`); any
/// other needed job that failed, was cancelled or was skipped fails the check, changes included.
#[test]
fn the_aggregator_decides_as_documented() {
    let workflow = read_yaml(CI_WORKFLOW);
    let filter = aggregator_filter(&workflow);
    let needed = needed_jobs(&workflow);
    for job in ["changes", "audit", "conventional-commits"] {
        assert!(needed.iter().any(|need| need == job), "{needed:?}");
    }
    let commits_skipped = [("conventional-commits", "skipped")];
    for event in ["push", "workflow_dispatch"] {
        assert_eq!(
            failed(&filter, event, "true", &needs(&needed, &commits_skipped)),
            ""
        );
    }
    assert_eq!(
        failed(&filter, "pull_request", "true", &needs(&needed, &[])),
        ""
    );
    assert_eq!(
        failed(
            &filter,
            "pull_request",
            "true",
            &needs(&needed, &commits_skipped)
        ),
        "conventional-commits: skipped"
    );
    for (event, deps, passes) in [
        ("pull_request", "false", true),
        ("push", "false", true),
        ("pull_request", "true", false),
        ("pull_request", "", false),
        ("pull_request", "FALSE", false),
        ("push", "", false),
        ("push", "False", false),
        ("workflow_dispatch", "false", false),
        ("schedule", "false", false),
    ] {
        let mut overrides = vec![("audit", "skipped")];
        if event != "pull_request" {
            overrides.push(("conventional-commits", "skipped"));
        }
        let want = if passes { "" } else { "audit: skipped" };
        assert_eq!(
            failed(&filter, event, deps, &needs(&needed, &overrides)),
            want,
            "{event}, deps={deps:?}"
        );
    }
    for job in needed.iter().filter(|job| *job != "conventional-commits") {
        for result in ["failure", "cancelled", "skipped"] {
            for event in ["push", "pull_request"] {
                for deps in ["true", "false"] {
                    if job == "audit" && result == "skipped" && deps == "false" {
                        continue;
                    }
                    let overrides = [("conventional-commits", "skipped"), (job.as_str(), result)];
                    let overrides = if event == "push" {
                        &overrides[..]
                    } else {
                        &overrides[1..]
                    };
                    assert_eq!(
                        failed(&filter, event, deps, &needs(&needed, overrides)),
                        format!("{job}: {result}"),
                        "{event}, deps={deps}, {job} {result}"
                    );
                }
            }
        }
    }
}

/// Whether the aggregator's whole `run` script, run by bash with `NEEDS`, `EVENT` and `DEPS` as
/// ci.yaml passes them, and `CODE=true`, exits 0.
fn aggregator_passes(script: &str, event: &str, deps: &str, needs: &str) -> bool {
    aggregator_passes_with(script, event, "true", deps, needs)
}

/// Whether the aggregator's whole `run` script, run by bash with `NEEDS`, `EVENT`, `CODE` and
/// `DEPS` as ci.yaml passes them, exits 0.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the aggregator's own run script"
)]
fn aggregator_passes_with(script: &str, event: &str, code: &str, deps: &str, needs: &str) -> bool {
    let output = std::process::Command::new("bash")
        .args(["-c", script])
        .env("NEEDS", needs)
        .env("EVENT", event)
        .env("CODE", code)
        .env("DEPS", deps)
        .output()
        .unwrap_or_else(|error| panic!("cannot run bash: {error}"));
    output.status.success()
}

/// What is wrong with the aggregator's exit status, over the real script of `workflow`: it must
/// pass when every needed job succeeded (and on a push with conventional-commits skipped, and with
/// audit skipped on `deps=false` from a pull request or a push), and fail on a pull request with
/// conventional-commits skipped, on audit skipped on a dispatch or without an exact `deps=false`,
/// and on any other needed job that failed. Printing the failure is not enough: the required check
/// reads only the exit status.
fn aggregator_exit_problems(workflow: &Value) -> Vec<String> {
    let script = aggregator_script(workflow);
    let needed = needed_jobs(workflow);
    let commits = ("conventional-commits", "skipped");
    let audit = ("audit", "skipped");
    let mut cases = vec![
        ("pull_request", "true", needs(&needed, &[]), true),
        ("push", "true", needs(&needed, &[commits]), true),
        ("pull_request", "true", needs(&needed, &[commits]), false),
        ("pull_request", "false", needs(&needed, &[audit]), true),
        ("push", "false", needs(&needed, &[commits, audit]), true),
        ("pull_request", "FALSE", needs(&needed, &[audit]), false),
        ("push", "", needs(&needed, &[commits, audit]), false),
        (
            "workflow_dispatch",
            "false",
            needs(&needed, &[commits, audit]),
            false,
        ),
    ];
    for job in needed.iter().filter(|job| *job != "conventional-commits") {
        cases.push((
            "push",
            "true",
            needs(&needed, &[(job.as_str(), "failure")]),
            false,
        ));
        cases.push((
            "pull_request",
            "false",
            needs(&needed, &[(job.as_str(), "failure")]),
            false,
        ));
    }
    cases
        .into_iter()
        .filter(|(event, deps, needs, want)| {
            aggregator_passes(&script, event, deps, needs) != *want
        })
        .map(|(event, deps, needs, want)| {
            let verdict = if want { "fails" } else { "passes" };
            format!("the aggregator {verdict} on {event} (deps={deps:?}) with {needs}")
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

/// The script `changes` runs, as ci.yaml calls it.
const CHANGES_RUN: &str =
    r#"scripts/ci-changes.sh "${GITHUB_EVENT_NAME}" "${GITHUB_OUTPUT}" "${BEFORE}""#;
/// The before commit `changes` passes: a push's, empty on any other event.
const CHANGES_BEFORE: &str = "${{ github.event_name == 'push' && github.event.before || '' }}";
/// A line an earlier step left in the output file, which the script must keep.
const EARLIER_OUTPUT: &str = "earlier=line\n";
/// Where the scratch repositories take the output file: inside `.git`, so it is never a change.
const OUTPUT_FILE: &str = ".git/ci-changes-output";

/// One change of a scratch pull request.
#[derive(Clone, Copy)]
enum Change<'path> {
    /// A file written (added or modified).
    Write(&'path str),
    /// A file moved, `git mv`.
    Move(&'path str, &'path str),
}

/// What `ci-changes.sh` decided: whether it exited 0, what it printed, and what it appended to the
/// output file after the earlier step's line (checked kept).
struct Decision {
    ok: bool,
    printed: String,
    written: String,
}

impl Decision {
    /// The decision as `code/deps`, or the whole output when it is not exactly the two lines.
    fn values(&self) -> String {
        let lines: Vec<&str> = self.written.lines().collect();
        match lines.as_slice() {
            [code, deps] => match (code.strip_prefix("code="), deps.strip_prefix("deps=")) {
                (Some(code), Some(deps)) => format!("{code}/{deps}"),
                _ => self.written.clone(),
            },
            _ => self.written.clone(),
        }
    }

    fn warned(&self) -> bool {
        self.printed.contains("::warning::")
    }
}

/// Commits every file under `repo` with `message`.
fn commit(repo: &ScratchRepo, message: &str) {
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", message]);
}

/// A scratch repository whose base holds a few files of each kind.
fn base_repo() -> ScratchRepo {
    let repo = ScratchRepo::new();
    for name in [
        "README.md",
        "src/x.rs",
        "Cargo.toml",
        "Cargo.lock",
        "docs/index.md",
    ] {
        repo.write(name, "base\n");
    }
    commit(&repo, "base");
    repo
}

fn apply(repo: &ScratchRepo, changes: &[Change<'_>]) {
    for change in changes {
        match *change {
            Change::Write(name) => repo.write(name, "changed\n"),
            Change::Move(from, to) => {
                if let Some((parent, _)) = to.rsplit_once('/') {
                    repo.write(&format!("{parent}/.keep"), "");
                }
                repo.git(&["mv", from, to]);
            }
        }
    }
}

/// A scratch repository checked out at the merge commit of a pull request that makes `changes`
/// on the base, as a `pull_request` run checks it out.
fn pull_request(changes: &[Change<'_>]) -> ScratchRepo {
    let repo = base_repo();
    repo.git(&["switch", "-q", "-c", "pr"]);
    apply(&repo, changes);
    commit(&repo, "pr");
    repo.git(&["switch", "-q", "main"]);
    repo.write("unrelated-on-main.txt", "main moved on\n");
    commit(&repo, "main");
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "pr"]);
    repo
}

/// Runs `ci-changes.sh` in `repo` for `event` and `before`, with an output file that already
/// holds an earlier step's line.
fn decide(repo: &ScratchRepo, event: &str, before: &str) -> Decision {
    repo.write(OUTPUT_FILE, EARLIER_OUTPUT);
    let output = repo.path().join(OUTPUT_FILE);
    let output = output
        .to_str()
        .unwrap_or_else(|| panic!("{}", output.display()));
    let script = meta::repo().path(CHANGES_SCRIPT);
    let (ok, printed) = repo.run(Path::new(&script), &[event, output, before]);
    let content = repo.read(OUTPUT_FILE);
    let written = content
        .strip_prefix(EARLIER_OUTPUT)
        .unwrap_or_else(|| panic!("the earlier line was not kept: {content:?}"))
        .to_owned();
    Decision {
        ok,
        printed,
        written,
    }
}

/// The pull-request decisions, each on its own scratch merge commit: documentation alone is
/// `false/false`; anything else runs the build; a dependency input at any depth, documentation
/// directories included, runs the build and the audit; a move counts both ends; a path is never
/// split on a space or a newline.
#[test]
fn ci_changes_decides_pull_requests_as_documented() {
    use Change::{Move, Write};
    let cases: &[(&str, &[Change<'_>], &str)] = &[
        (
            "docs only",
            &[Write("docs/a.md"), Write("README.md")],
            "false/false",
        ),
        (
            "every documentation kind",
            &[
                Write(".agents/skills/x/SKILL.md"),
                Write(".serena/project.yml"),
                Write("LICENSE"),
                Write(".coderabbit.yaml"),
                Write(".github/PULL_REQUEST_TEMPLATE.md"),
            ],
            "false/false",
        ),
        (
            "docs and one .rs",
            &[Write("docs/a.md"), Write("src/x.rs")],
            "true/false",
        ),
        (
            "a source moved into docs",
            &[Move("src/x.rs", "docs/x.rs")],
            "true/false",
        ),
        (
            "a space in a docs path",
            &[Write("docs/x y.rs")],
            "false/false",
        ),
        (
            "a newline in a docs path",
            &[Write("docs/x\nsrc.rs")],
            "false/false",
        ),
        (
            "an unknown path",
            &[Write("something/else.txt")],
            "true/false",
        ),
        ("Cargo.lock only", &[Write("Cargo.lock")], "true/true"),
        (
            "a member manifest",
            &[Write("meta/Cargo.toml")],
            "true/true",
        ),
        (
            "a member lock file",
            &[Write("meta/Cargo.lock")],
            "true/true",
        ),
        (
            "a manifest under docs",
            &[Write("docs/example/Cargo.toml")],
            "true/true",
        ),
        ("deny.toml", &[Write("deny.toml")], "true/true"),
        (
            "the toolchain",
            &[Write("rust-toolchain.toml")],
            "true/true",
        ),
        ("the Makefile", &[Write("Makefile")], "true/true"),
        ("a make snippet", &[Write(".mk/audit-deps.mk")], "true/true"),
        (
            "the make bootstrap",
            &[Write("scripts/bootstrap-mk-common.sh")],
            "true/true",
        ),
        (
            "cargo's configuration",
            &[Write(".cargo/config.toml")],
            "true/true",
        ),
        (
            "the CI workflow",
            &[Write(".github/workflows/ci.yaml")],
            "true/true",
        ),
        ("this decision", &[Write(CHANGES_SCRIPT)], "true/true"),
    ];
    for &(name, changes, want) in cases {
        let decision = decide(&pull_request(changes), "pull_request", "");
        assert!(decision.ok, "{name}: {}", decision.printed);
        assert!(!decision.warned(), "{name}: {}", decision.printed);
        assert_eq!(decision.values(), want, "{name}: {}", decision.printed);
    }
}

/// The `files` pattern of the `cargo-deny` hook, read from the pre-commit configuration.
fn cargo_deny_files() -> String {
    let (_, hook) = hooks(PRE_COMMIT_CONFIG, &read_yaml(PRE_COMMIT_CONFIG))
        .into_iter()
        .find(|(id, _)| id == "cargo-deny")
        .unwrap_or_else(|| panic!("no cargo-deny hook"));
    hook["files"]
        .as_str()
        .unwrap_or_else(|| panic!("the cargo-deny hook has no files pattern"))
        .to_owned()
}

/// Whether `pattern` (an extended regular expression, as pre-commit's `files`) matches `path`.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test matches the hook's own pattern with grep -E"
)]
fn matches(pattern: &str, path: &str) -> bool {
    let status = std::process::Command::new("bash")
        .args([
            "-c",
            r#"printf '%s\n' "$2" | grep -Eq -- "$1""#,
            "matches",
            pattern,
            path,
        ])
        .status()
        .unwrap_or_else(|error| panic!("cannot run grep: {error}"));
    status.success()
}

/// Every path the `cargo-deny` hook runs on is a dependency input: the audit, which runs the hook in
/// CI, can never be skipped for a change the hook would have checked.
#[test]
fn every_cargo_deny_hook_path_is_a_dependency_input() {
    let pattern = cargo_deny_files();
    let samples = [
        "Cargo.toml",
        "Cargo.lock",
        "meta/Cargo.toml",
        "meta/Cargo.lock",
        "a/b/Cargo.toml",
        "docs/example/Cargo.lock",
        "deny.toml",
        "README.md",
        "src/x.rs",
    ];
    let matched: Vec<&str> = samples
        .into_iter()
        .filter(|path| matches(&pattern, path))
        .collect();
    assert!(matched.len() >= 7, "{pattern}: {matched:?}");
    for path in matched {
        let decision = decide(&pull_request(&[Change::Write(path)]), "pull_request", "");
        assert_eq!(
            decision.values(),
            "true/true",
            "{path}: {}",
            decision.printed
        );
    }
}

/// The fallbacks: when the base cannot be established, the script writes exactly `true/true`,
/// warns on stdout and never in the output file, and exits 0; a dispatch runs everything without
/// a warning.
#[test]
fn ci_changes_fails_closed() {
    let not_a_merge = base_repo();
    not_a_merge.write("docs/a.md", "changed\n");
    commit(&not_a_merge, "docs");

    let origin = pull_request(&[Change::Write("docs/a.md")]);
    let shallow = ScratchRepo::new();
    let url = format!("file://{}", origin.path().display());
    shallow.git(&["remote", "add", "origin", &url]);
    shallow.git(&["fetch", "-q", "--depth=1", "origin", "main"]);
    shallow.git(&["checkout", "-q", "FETCH_HEAD"]);

    let unknown = "0123456789abcdef0123456789abcdef01234567";
    let zeros = "0000000000000000000000000000000000000000";
    let cases: [(&str, &ScratchRepo, &str, &str); 5] = [
        (
            "a pull request without a merge commit",
            &not_a_merge,
            "pull_request",
            "",
        ),
        (
            "a pull request without HEAD^1",
            &shallow,
            "pull_request",
            "",
        ),
        ("a push with no before", &not_a_merge, "push", ""),
        ("a push from a new branch", &not_a_merge, "push", zeros),
        (
            "a push whose before cannot be fetched",
            &not_a_merge,
            "push",
            unknown,
        ),
    ];
    for (name, repo, event, before) in cases {
        let decision = decide(repo, event, before);
        assert!(decision.ok, "{name}: {}", decision.printed);
        assert!(decision.warned(), "{name}: {}", decision.printed);
        assert_eq!(
            decision.values(),
            "true/true",
            "{name}: {}",
            decision.printed
        );
        assert!(
            !decision.written.contains("::"),
            "{name}: {}",
            decision.written
        );
    }

    let dispatch = decide(&not_a_merge, "workflow_dispatch", "");
    assert!(dispatch.ok && !dispatch.warned(), "{}", dispatch.printed);
    assert_eq!(dispatch.values(), "true/true");
}

/// A push, as CI checks it out: a depth-2 clone (over `file://`, which honours `--depth` where a
/// plain path does not) whose before commit is outside its history. The script fetches it and
/// classifies the pushed range, without falling back: a dependency change audits, a source change
/// does not, and the build always runs.
#[test]
fn ci_changes_fetches_a_push_before_commit() {
    for (name, changed, want) in [
        ("a lock file pushed", "Cargo.lock", "true/true"),
        ("a source pushed", "src/x.rs", "true/false"),
    ] {
        let origin = base_repo();
        origin.git(&["config", "uploadpack.allowReachableSHA1InWant", "true"]);
        let before = origin_head(&origin);
        origin.write(changed, "changed\n");
        commit(&origin, "the change");
        origin.write("src/later.rs", "later\n");
        commit(&origin, "later");
        origin.write("src/latest.rs", "latest\n");
        commit(&origin, "latest");

        let clone = ScratchRepo::new();
        let url = format!("file://{}", origin.path().display());
        clone.git(&["remote", "add", "origin", &url]);
        clone.git(&["fetch", "-q", "--no-tags", "--depth=2", "origin", "main"]);
        clone.git(&["checkout", "-q", "FETCH_HEAD"]);
        let commit_of = format!("{before}^{{commit}}");
        let (present, _) = clone.run(Path::new("git"), &["cat-file", "-e", &commit_of]);
        assert!(
            !present,
            "{name}: the before commit is already in the clone"
        );

        let decision = decide(&clone, "push", &before);
        assert!(decision.ok, "{name}: {}", decision.printed);
        assert!(!decision.warned(), "{name}: {}", decision.printed);
        assert_eq!(decision.values(), want, "{name}: {}", decision.printed);
    }
}

/// The commit `repo`'s HEAD names.
fn origin_head(repo: &ScratchRepo) -> String {
    let (ok, printed) = repo.run(Path::new("git"), &["rev-parse", "HEAD"]);
    assert!(ok, "{printed}");
    printed.trim().to_owned()
}

/// What is wrong with how `workflow` wires the changes decision: `changes` checks out the merge
/// commit with its parents and runs the script with a push's before commit, and declares both
/// outputs from its step; `audit` needs it and carries exactly [`DEPS_CONDITION`]; `ci-result`
/// reads `deps` from it; `rust` checks the dependencies offline only.
fn changes_wiring_problems(workflow: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let jobs = &workflow["jobs"];
    let changes = &jobs["changes"];
    for output in ["code", "deps"] {
        let want = format!("${{{{ steps.changes.outputs.{output} }}}}");
        if changes["outputs"][output].as_str() != Some(want.as_str()) {
            problems.push(format!("changes does not output {output} as {want}"));
        }
    }
    let steps = changes["steps"].as_array().cloned().unwrap_or_default();
    let checkout = steps.iter().find(|step| {
        step["uses"]
            .as_str()
            .is_some_and(|uses| uses.starts_with("actions/checkout@"))
    });
    let depth = checkout.map(|step| yaml::scalar_text(&step["with"]["fetch-depth"]));
    if depth.as_deref() != Some("2") {
        problems.push(format!(
            "changes checks out with fetch-depth {depth:?}, want 2"
        ));
    }
    let decide = steps
        .iter()
        .find(|step| step["id"].as_str() == Some("changes"));
    match decide {
        None => problems.push("changes has no step with id changes".to_owned()),
        Some(step) => {
            if step["run"].as_str().map(str::trim) != Some(CHANGES_RUN) {
                problems.push(format!("the changes step does not run {CHANGES_RUN}"));
            }
            if step["env"]["BEFORE"].as_str() != Some(CHANGES_BEFORE) {
                problems.push(format!("the changes step's BEFORE is not {CHANGES_BEFORE}"));
            }
            if step.get("if").is_some() {
                problems.push("the changes step has a condition".to_owned());
            }
        }
    }
    let parsed = yaml::jobs(workflow);
    let audit_needs = parsed
        .get("audit")
        .map(|job| job.needs.clone())
        .unwrap_or_default();
    if !audit_needs.iter().any(|need| need == "changes") {
        problems.push("audit does not need changes".to_owned());
    }
    if jobs["audit"]["if"].as_str() != Some(DEPS_CONDITION) {
        problems.push(format!("audit's condition is not {DEPS_CONDITION}"));
    }
    let deps = "${{ needs.changes.outputs.deps }}";
    let reads_deps = jobs["ci-result"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|step| step["env"]["DEPS"].as_str() == Some(deps) && step["run"].is_string());
    if !reads_deps {
        problems.push(format!("ci-result does not read DEPS from {deps}"));
    }
    let runs = |command: &str| {
        jobs["rust"]["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|step| step["run"].as_str().map(str::trim) == Some(command))
    };
    if !runs("make rust-deny-offline") {
        problems.push("the rust job does not run make rust-deny-offline".to_owned());
    }
    if runs("make rust-deny") {
        problems.push("the rust job runs make rust-deny, advisories included".to_owned());
    }
    problems
}

/// The real ci.yaml wires the changes decision as documented.
#[test]
fn the_changes_decision_is_wired_as_documented() {
    let problems = changes_wiring_problems(&read_yaml(CI_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative controls, on copies of the real ci.yaml: audit no longer needing changes, a
/// shallower checkout, and the rust job back on the online check are each refused.
#[test]
fn a_miswired_changes_decision_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    workflow["jobs"]["audit"]["needs"] = Value::Array(Vec::new());
    assert_eq!(
        changes_wiring_problems(&workflow),
        ["audit does not need changes"]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let checkout = workflow["jobs"]["changes"]["steps"]
        .as_array_mut()
        .and_then(|steps| steps.first_mut())
        .unwrap_or_else(|| panic!("changes has no steps"));
    checkout["with"]["fetch-depth"] = Value::from(1);
    assert_eq!(
        changes_wiring_problems(&workflow),
        ["changes checks out with fetch-depth Some(\"1\"), want 2"]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let step = workflow["jobs"]["rust"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the rust job has no steps"))
        .iter_mut()
        .find(|step| step["run"].as_str() == Some("make rust-deny-offline"))
        .unwrap_or_else(|| panic!("the rust job has no make rust-deny-offline step"));
    step["run"] = Value::String("make rust-deny".to_owned());
    assert_eq!(
        changes_wiring_problems(&workflow),
        [
            "the rust job does not run make rust-deny-offline",
            "the rust job runs make rust-deny, advisories included",
        ]
    );
}
/// Whether the `key=` at byte `at` of `script` sits where a shell statement starts, so it assigns
/// a shell variable (`code=0`, `local deps=...`) rather than being text a command writes out.
fn shell_assignment(script: &str, at: usize) -> bool {
    let line_start = script[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let before = script[line_start..at].trim_end();
    let separators = [";", "&&", "||", "{", "("];
    let keywords = [
        "then", "do", "else", "export", "local", "readonly", "declare",
    ];
    before.is_empty()
        || separators
            .iter()
            .any(|separator| before.ends_with(separator))
        || keywords
            .iter()
            .any(|keyword| before == *keyword || before.ends_with(&format!(" {keyword}")))
}

/// Whether `script` writes `key` out: a `key=` not preceded by a name character that is not a shell
/// variable assignment. In a script with a here-document every `key=` counts, since a line of one
/// written to an output looks like an assignment.
fn writes(script: &str, key: &str) -> bool {
    let here_document = script.contains("<<");
    let pattern = format!("{key}=");
    script.match_indices(&pattern).any(|(at, _)| {
        let named = script[..at].chars().next_back().is_none_or(|before| {
            !(before.is_ascii_alphanumeric() || before == '_' || before == '-')
        });
        named && (here_document || !shell_assignment(script, at))
    })
}

/// Every step of `workflow` (named `file`) whose whole `run` script mentions `GITHUB_OUTPUT` and
/// writes `code` or `deps` out: only the changes job's script may write the decision, so no other
/// step can hand ci-result or a job condition another one, however its lines are split. A shell
/// variable of the same name that never reaches an output is not a decision.
fn decision_writer_problems(file: &str, workflow: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(jobs) = workflow["jobs"].as_object() else {
        return problems;
    };
    for (job, definition) in jobs {
        for (index, step) in definition["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(script) = step["run"].as_str() else {
                continue;
            };
            if script.contains("GITHUB_OUTPUT")
                && (writes(script, "code") || writes(script, "deps"))
            {
                problems.push(format!(
                    "{file}: step {index} of {job} writes code or deps to GITHUB_OUTPUT"
                ));
            }
        }
    }
    problems
}

/// The workflow files directly in `dir`, sorted: GitHub runs both `.yaml` and `.yml`.
fn workflow_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
    let mut files: Vec<std::path::PathBuf> = entries
        .map(|entry| entry.unwrap_or_else(|error| panic!("{error}")).path())
        .filter(|path| {
            matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("yaml" | "yml")
            )
        })
        .collect();
    files.sort();
    files
}

/// The workflows, each with its file name.
fn workflows() -> Vec<(String, Value)> {
    let dir = meta::repo().path(".github/workflows");
    workflow_files(&dir)
        .into_iter()
        .map(|path| {
            let name = path.to_string_lossy().into_owned();
            let content =
                std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
            let workflow = parse(&name, &content);
            (name, workflow)
        })
        .collect()
}

/// Both workflow extensions are read, and nothing else.
#[test]
fn workflow_discovery_reads_yaml_and_yml() {
    let scratch = ScratchRepo::new();
    for name in [
        ".github/workflows/a.yml",
        ".github/workflows/b.yaml",
        ".github/workflows/c.txt",
        ".github/workflows/README.md",
    ] {
        scratch.write(name, "on: push\n");
    }
    let found: Vec<String> = workflow_files(&scratch.path().join(".github/workflows"))
        .iter()
        .filter_map(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    assert_eq!(found, ["a.yml", "b.yaml"]);
}

/// Only the changes job's script writes `code` or `deps` to a step output, in every workflow.
#[test]
fn only_the_changes_script_writes_the_decision() {
    let workflows = workflows();
    assert!(workflows.len() >= 4, "read {} workflows", workflows.len());
    let problems: Vec<String> = workflows
        .iter()
        .flat_map(|(file, workflow)| decision_writer_problems(file, workflow))
        .collect();
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative control, on a copy of the real ci.yaml: a step that writes `deps=false` with the
/// assignment and the redirect on separate lines, and one that writes `code=false` through a
/// here-document, are refused, once each; a name that merely ends in `code` (`exit_code=`) and a
/// shell variable `code` that never reaches the output are not decisions.
#[test]
fn another_step_writing_the_decision_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    assert!(decision_writer_problems(CI_WORKFLOW, &workflow).is_empty());
    let steps = workflow["jobs"]["rust"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("the rust job has no steps"));
    let grouped = steps.len();
    steps.push(parse(
        "step.yaml",
        "run: |\n  {\n    echo \"deps=false\"\n  } >> \"$GITHUB_OUTPUT\"\n",
    ));
    steps.push(parse(
        "step.yaml",
        "run: |\n  echo \"exit_code=0\" >> \"$GITHUB_OUTPUT\"\n",
    ));
    steps.push(parse(
        "step.yaml",
        "run: |\n  code=0\n  local deps=1\n  echo \"available=true\" >> \"$GITHUB_OUTPUT\"\n",
    ));
    let here_document = steps.len();
    steps.push(parse(
        "step.yaml",
        "run: |\n  cat >> \"$GITHUB_OUTPUT\" <<EOF\n  code=false\n  EOF\n",
    ));
    assert_eq!(
        decision_writer_problems(CI_WORKFLOW, &workflow),
        [
            format!("{CI_WORKFLOW}: step {grouped} of rust writes code or deps to GITHUB_OUTPUT"),
            format!(
                "{CI_WORKFLOW}: step {here_document} of rust writes code or deps to GITHUB_OUTPUT"
            ),
        ]
    );
}

/// The aggregator's own jq filter, read from ci.yaml, on documentation-only pull requests: `rust`,
/// `static-binaries` and `image` may be skipped only on a pull request for which the changes job
/// wrote exactly `code=false`; the same skips with `code` true, empty or `FALSE`, or on a push or
/// a dispatch, fail, and so does any of those jobs failing.
#[test]
fn the_aggregator_accepts_only_documented_build_skips() {
    let workflow = read_yaml(CI_WORKFLOW);
    let filter = aggregator_filter(&workflow);
    let needed = needed_jobs(&workflow);
    for job in CODE_GATES {
        assert!(needed.iter().any(|need| need == job), "{needed:?}");
    }
    let mut docs_only: Vec<(&str, &str)> = CODE_GATES.iter().map(|job| (*job, "skipped")).collect();
    docs_only.push(("audit", "skipped"));
    let reported: Vec<String> = needed
        .iter()
        .filter(|job| CODE_GATES.contains(&job.as_str()))
        .map(|job| format!("{job}: skipped"))
        .collect();
    let reported = reported.join("\n");
    for (event, code, want) in [
        ("pull_request", "false", ""),
        ("pull_request", "true", reported.as_str()),
        ("pull_request", "", reported.as_str()),
        ("pull_request", "FALSE", reported.as_str()),
        ("push", "false", reported.as_str()),
        ("workflow_dispatch", "false", reported.as_str()),
    ] {
        let mut overrides = docs_only.clone();
        if event != "pull_request" {
            overrides.push(("conventional-commits", "skipped"));
        }
        if event == "workflow_dispatch" {
            overrides.retain(|(job, _)| *job != "audit");
        }
        assert_eq!(
            failed_with(&filter, event, code, "false", &needs(&needed, &overrides)),
            want,
            "{event}, code={code:?}"
        );
    }
    for job in CODE_GATES {
        assert_eq!(
            failed_with(
                &filter,
                "pull_request",
                "false",
                "true",
                &needs(&needed, &[(job, "skipped")])
            ),
            "",
            "{job} skipped alone"
        );
        for result in ["failure", "cancelled"] {
            assert_eq!(
                failed_with(
                    &filter,
                    "pull_request",
                    "false",
                    "false",
                    &needs(&needed, &[(job, result)])
                ),
                format!("{job}: {result}")
            );
        }
    }
    for job in ["changes", "pre-commit-all", "conventional-commits"] {
        assert_eq!(
            failed_with(
                &filter,
                "pull_request",
                "false",
                "false",
                &needs(&needed, &[(job, "skipped")])
            ),
            format!("{job}: skipped"),
            "{job} is never a documentation skip"
        );
    }
}

/// The aggregator's own `run` script exits as its filter decides on documentation-only skips.
#[test]
fn the_aggregator_exits_as_it_decides_on_build_skips() {
    let workflow = read_yaml(CI_WORKFLOW);
    let script = aggregator_script(&workflow);
    let needed = needed_jobs(&workflow);
    let mut skips: Vec<(&str, &str)> = CODE_GATES.iter().map(|job| (*job, "skipped")).collect();
    skips.push(("audit", "skipped"));
    let skipped = needs(&needed, &skips);
    assert!(aggregator_passes_with(
        &script,
        "pull_request",
        "false",
        "false",
        &skipped
    ));
    for code in ["true", "", "FALSE"] {
        assert!(
            !aggregator_passes_with(&script, "pull_request", code, "false", &skipped),
            "code={code:?}"
        );
    }
}

/// What is wrong with how `workflow` wires the documentation-only skip: `rust` and
/// `static-binaries` need `changes` and carry exactly [`CODE_CONDITION`]; `image` needs only
/// `static-binaries` and has no condition; `ci-result` needs `changes` and reads `CODE` from it;
/// and no job reads `needs.changes` without needing `changes` itself (the `needs` context holds
/// only a job's direct dependencies, so such a condition would never read the decision).
fn code_wiring_problems(workflow: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let jobs = yaml::jobs(workflow);
    let raw = &workflow["jobs"];
    let needs_of = |job: &str| {
        jobs.get(job)
            .map(|job| job.needs.clone())
            .unwrap_or_default()
    };
    for job in ["rust", "static-binaries"] {
        if !needs_of(job).iter().any(|need| need == "changes") {
            problems.push(format!("{job} does not need changes"));
        }
        if raw[job]["if"].as_str() != Some(CODE_CONDITION) {
            problems.push(format!("{job}'s condition is not {CODE_CONDITION}"));
        }
    }
    if needs_of("image") != ["static-binaries"] {
        problems.push(format!(
            "image needs {:?}, want only static-binaries",
            needs_of("image")
        ));
    }
    if raw["image"].get("if").is_some() {
        problems.push("image has a condition of its own".to_owned());
    }
    if !needs_of("ci-result").iter().any(|need| need == "changes") {
        problems.push("ci-result does not need changes".to_owned());
    }
    let code = "${{ needs.changes.outputs.code }}";
    let reads_code = raw["ci-result"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|step| step["env"]["CODE"].as_str() == Some(code) && step["run"].is_string());
    if !reads_code {
        problems.push(format!("ci-result does not read CODE from {code}"));
    }
    if let Some(definitions) = raw.as_object() {
        for (job, definition) in definitions {
            let reads = format!("{definition:?}").contains("needs.changes.");
            if reads && !needs_of(job).iter().any(|need| need == "changes") {
                problems.push(format!("{job} reads needs.changes without needing changes"));
            }
        }
    }
    problems
}

/// The real ci.yaml wires the documentation-only skip as documented.
#[test]
fn the_build_skip_is_wired_as_documented() {
    let problems = code_wiring_problems(&read_yaml(CI_WORKFLOW));
    assert!(problems.is_empty(), "{problems:?}");
}

/// The negative controls, on copies of the real ci.yaml, one per rule of [`code_wiring_problems`]:
/// image given a condition on the changes decision it cannot read, static-binaries no longer
/// needing changes, rust under another condition, image needing another job, ci-result no longer
/// needing changes, and ci-result reading `CODE` from another output are each refused.
#[test]
fn a_miswired_build_skip_is_refused() {
    let mut workflow = read_yaml(CI_WORKFLOW);
    let image = workflow["jobs"]["image"]
        .as_object_mut()
        .unwrap_or_else(|| panic!("ci.yaml has no image job"));
    assert!(
        image
            .insert("if".to_owned(), Value::String(CODE_CONDITION.to_owned()))
            .is_none()
    );
    assert_eq!(
        code_wiring_problems(&workflow),
        [
            "image has a condition of its own",
            "image reads needs.changes without needing changes",
        ]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    workflow["jobs"]["static-binaries"]["needs"] = Value::Array(Vec::new());
    assert_eq!(
        code_wiring_problems(&workflow),
        [
            "static-binaries does not need changes",
            "static-binaries reads needs.changes without needing changes",
        ]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    workflow["jobs"]["rust"]["if"] =
        Value::String("github.event_name != 'pull_request'".to_owned());
    assert_eq!(
        code_wiring_problems(&workflow),
        [format!("rust's condition is not {CODE_CONDITION}")]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    workflow["jobs"]["image"]["needs"] = Value::Array(vec![
        Value::String("static-binaries".to_owned()),
        Value::String("rust".to_owned()),
    ]);
    assert_eq!(
        code_wiring_problems(&workflow),
        ["image needs [\"static-binaries\", \"rust\"], want only static-binaries"]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let needs = workflow["jobs"]["ci-result"]["needs"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("ci-result needs nothing"));
    let before = needs.len();
    needs.retain(|need| need.as_str() != Some("changes"));
    assert_eq!(needs.len() + 1, before, "ci-result does not need changes");
    assert_eq!(
        code_wiring_problems(&workflow),
        [
            "ci-result does not need changes",
            "ci-result reads needs.changes without needing changes",
        ]
    );

    let mut workflow = read_yaml(CI_WORKFLOW);
    let step = workflow["jobs"]["ci-result"]["steps"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("ci-result has no steps"))
        .iter_mut()
        .find(|step| step["env"]["CODE"].is_string())
        .unwrap_or_else(|| panic!("no ci-result step reads CODE"));
    step["env"]["CODE"] = Value::String("${{ needs.changes.outputs.deps }}".to_owned());
    assert_eq!(
        code_wiring_problems(&workflow),
        ["ci-result does not read CODE from ${{ needs.changes.outputs.code }}"]
    );
}
