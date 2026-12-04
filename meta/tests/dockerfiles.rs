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

//! The shipped image: the pinned frontend and the five stages. The frontend rule is
//! `repo_meta::image`'s; the stage rules are this repository's own, since repo-meta's `BasePolicy`
//! knows no internal stages, while two targets here share one base stage. Their negative controls
//! run them on altered copies of the real file. The label values are checked here as well as by the
//! `droast` hook (droast.toml's schema), so a dropped or unknown label fails a test without droast
//! on PATH. The build context, the root, is filtered by the ignore file beside the Dockerfile.

use repo_meta::dockerfile::{self, Stage};
use repo_meta::image::syntax_problems;
use repo_meta::{Problem, report};

const SHIPPED_DOCKERFILE: &str = "deployments/docker/Dockerfile";
/// The stages, in order. The last one is the default target, so `runtime` must stay last.
const STAGES: &[&str] = &["build", "dist", "base", "prebuilt", "runtime"];
/// The external bases: each stage's dhi.io repository, pinned by an explicit tag alone: deliberately
/// not by digest, since dhi.io rebuilds its tags too often to follow by digest.
const EXTERNAL: &[(&str, &str)] = &[("build", "dhi.io/rust"), ("base", "dhi.io/static")];
/// The internal ones: the `dist` context's placeholder, and the two targets on the one base.
const INTERNAL: &[(&str, &str)] = &[
    ("dist", "scratch"),
    ("prebuilt", "base"),
    ("runtime", "base"),
];
/// What each target puts on the base: the release asset of the target platform, from the `dist`
/// context, or the build stage's binary, both where the entrypoint, the image tests and the
/// release read it.
const BINARIES: &[(&str, &str)] = &[
    (
        "prebuilt",
        "COPY --from=dist --chmod=0755 gotilert-${TARGETOS}-${TARGETARCH} /usr/local/bin/gotilert",
    ),
    (
        "runtime",
        "COPY --from=build /out/gotilert /usr/local/bin/gotilert",
    ),
];
/// A well-formed digest, for the negative controls that pin a base by one.
const ANY_DIGEST: &str = "@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ENTRYPOINT: &str = r#"ENTRYPOINT ["/usr/local/bin/gotilert"]"#;
/// The fixed non-root user, set once in the base and by no target, so both targets run as it.
const USER: &str = "USER 65532:65532";
/// The command of the health check, set in the base so both targets probe their own `/healthz`.
const HEALTHCHECK_CMD: &str = r#"CMD ["/usr/local/bin/gotilert", "--healthcheck"]"#;
/// The port the gateway listens on by default, declared in the base.
const EXPOSE: &str = "EXPOSE 8008";
/// The stages that end up in a shipped image: none of them may run anything, so none has a shell.
const SHIPPED_STAGES: &[&str] = &["base", "prebuilt", "runtime"];
/// The instructions that run something or fetch something at build time.
const NO_SHELL: &[&str] = &["RUN", "SHELL", "ADD"];
/// The seven OCI labels, the description aside (any non-empty text), fed by the build arguments the
/// binary is stamped with.
const LABELS: &[(&str, &str)] = &[
    ("org.opencontainers.image.title", "gotilert"),
    (
        "org.opencontainers.image.source",
        "https://github.com/leinardi/gotilert",
    ),
    ("org.opencontainers.image.version", "${VERSION}"),
    ("org.opencontainers.image.revision", "${COMMIT}"),
    ("org.opencontainers.image.created", "${DATE}"),
    ("org.opencontainers.image.licenses", "MIT"),
];
const DESCRIPTION: &str = "org.opencontainers.image.description";
/// The ignore file `BuildKit` reads for this Dockerfile, and what it must keep out of the context
/// (the build stage copies the whole root): the repository's history, secrets, local artifacts and
/// what no build reads.
const DOCKERIGNORE: &str = "deployments/docker/Dockerfile.dockerignore";
const IGNORED: &[&str] = &[
    ".git",
    ".github",
    ".claude",
    ".agents",
    ".serena",
    ".env",
    "**/.env",
    ".env.*",
    "**/.env.*",
    "target",
    "dist",
];
/// Ignore files `BuildKit` never reads for the shipped Dockerfile while the one beside it exists.
const UNREAD_DOCKERIGNORES: &[&str] = &[".dockerignore", "deployments/docker/.dockerignore"];
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";

fn shipped() -> String {
    meta::repo().read(SHIPPED_DOCKERFILE)
}

/// Go: `TestSyntaxDirectiveIsPinned`. The `BuildKit` frontend that reads the Dockerfile is a
/// literal docker/dockerfile reference pinned by tag and digest: a bare docker/dockerfile:1.7 is a
/// tag that can be moved under a build, and Dependabot never updates the line (docs/internal/release.md).
#[test]
fn syntax_directive_is_pinned() {
    let problems = syntax_problems(SHIPPED_DOCKERFILE, &shipped(), true);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The one stage named `name`, or a problem.
fn named<'stages>(stages: &'stages [Stage], name: &str) -> Result<&'stages Stage, Problem> {
    dockerfile::stage_named(SHIPPED_DOCKERFILE, stages, name)
}

/// Whether `stage` has the instruction `line`, as [`Stage::joined`] writes it.
fn runs(stage: &Stage, line: &str) -> bool {
    stage.joined().lines().any(|joined| joined == line)
}

/// What is wrong with the stages of `content`: they must be exactly [`STAGES`], in order; each
/// external base a literal reference to its dhi.io repository by an explicit tag; each internal
/// stage from its stage; each target's binary copied where the entrypoint reads it; both targets
/// labelled alike (droast checks the default target's labels only); and the user, the health check
/// and the entrypoint set in the base, so both targets run them. No shipped stage runs, fetches or
/// sets a shell; the base exposes the gateway's port; the runtime target carries exactly the OCI
/// labels.
fn stage_problems(content: &str) -> Vec<Problem> {
    let stages = match dockerfile::parse(content) {
        Ok(stages) => stages,
        Err(error) => return vec![Problem::at(SHIPPED_DOCKERFILE, error.to_string())],
    };
    let mut problems = Vec::new();
    let found: Vec<&str> = stages.iter().map(|stage| stage.name.as_str()).collect();
    if found != STAGES {
        problems.push(Problem::at(
            SHIPPED_DOCKERFILE,
            format!("has the stages {found:?}, want {STAGES:?}"),
        ));
    }
    for &(name, repository) in EXTERNAL {
        match named(&stages, name) {
            Ok(stage)
                if dockerfile::tag_pinned(&stage.image)
                    && dockerfile::repository(&stage.image) == repository => {}
            Ok(stage) => problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!(
                    "stage {name:?} is FROM {:?}, want a literal {repository}:<tag>, with no digest",
                    stage.image
                ),
            )),
            Err(problem) => problems.push(problem),
        }
    }
    for &(name, from) in INTERNAL {
        match named(&stages, name) {
            Ok(stage) if stage.image == from => {}
            Ok(stage) => problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("stage {name:?} is FROM {:?}, want FROM {from}", stage.image),
            )),
            Err(problem) => problems.push(problem),
        }
    }
    for &(name, copy) in BINARIES {
        match named(&stages, name) {
            Ok(stage) if runs(stage, copy) => {}
            Ok(_) => problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("stage {name:?} does not run {copy:?}"),
            )),
            Err(problem) => problems.push(problem),
        }
    }
    if let (Ok(prebuilt), Ok(runtime)) = (named(&stages, "prebuilt"), named(&stages, "runtime")) {
        let (labels, wanted) = (dockerfile::labels(prebuilt), dockerfile::labels(runtime));
        if wanted.is_empty() || labels != wanted {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("the prebuilt target's labels {labels:?} are not the runtime target's {wanted:?}"),
            ));
        }
    }
    problems.extend(posture_problems(&stages));
    problems
}

/// The USER instructions of `stage`, as [`Stage::joined`] writes them.
fn users(stage: &Stage) -> Vec<String> {
    stage
        .instructions
        .iter()
        .filter(|instruction| instruction.keyword == "USER")
        .map(|instruction| format!("USER {}", instruction.args))
        .collect()
}

/// The ENTRYPOINT instructions of `stage`, as [`Stage::joined`] writes them.
fn entrypoints(stage: &Stage) -> Vec<String> {
    stage
        .joined()
        .lines()
        .filter(|joined| joined.starts_with("ENTRYPOINT "))
        .map(str::to_owned)
        .collect()
}

/// The HEALTHCHECK instructions of `stage`, as [`Stage::joined`] writes them.
fn health_checks(stage: &Stage) -> Vec<String> {
    stage
        .joined()
        .lines()
        .filter(|joined| joined.starts_with("HEALTHCHECK "))
        .map(str::to_owned)
        .collect()
}

/// What the targets set that would override the base's user, health check or entrypoint.
fn target_override_problems(stages: &[Stage]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for name in ["prebuilt", "runtime"] {
        if let Ok(stage) = named(stages, name)
            && let users = users(stage)
            && !users.is_empty()
        {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("stage {name:?} sets {users:?}, overriding the base's {USER}"),
            ));
        }
        if let Ok(stage) = named(stages, name)
            && let checks = health_checks(stage)
            && !checks.is_empty()
        {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("stage {name:?} sets {checks:?}, overriding the base's health check"),
            ));
        }
        if let Ok(stage) = named(stages, name)
            && let entrypoints = entrypoints(stage)
            && !entrypoints.is_empty()
        {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("stage {name:?} sets {entrypoints:?}, overriding the base's {ENTRYPOINT}"),
            ));
        }
    }
    problems
}

/// What is wrong with the posture of the shipped stages: no shipped stage runs, fetches or sets a
/// shell; the base sets the user, the port, the one health check and the one entrypoint, and no
/// target overrides the user, the health check or the entrypoint, so both targets run them; the runtime target carries
/// exactly the OCI labels.
fn posture_problems(stages: &[Stage]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for &name in SHIPPED_STAGES {
        let Ok(stage) = named(stages, name) else {
            continue;
        };
        for instruction in &stage.instructions {
            if NO_SHELL.contains(&instruction.keyword.as_str()) {
                problems.push(Problem::at(
                    SHIPPED_DOCKERFILE,
                    format!(
                        "stage {name:?} carries {} {}; a shipped stage has no shell",
                        instruction.keyword, instruction.args
                    ),
                ));
            }
        }
    }
    if let Ok(runtime) = named(stages, "runtime") {
        let labels = dockerfile::labels(runtime);
        let mut wanted: std::collections::BTreeMap<String, String> = LABELS
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        let description = labels.get(DESCRIPTION).cloned();
        if description.as_deref().is_none_or(str::is_empty) {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!("the runtime target has no {DESCRIPTION}, or an empty one"),
            ));
        }
        if let Some(description) = description {
            wanted.insert(DESCRIPTION.to_owned(), description);
        }
        if labels != wanted {
            problems.push(Problem::at(
                SHIPPED_DOCKERFILE,
                format!(
                    "the runtime target's labels are {labels:?}, want {wanted:?} with a description"
                ),
            ));
        }
    }
    problems.extend(target_override_problems(stages));
    match named(stages, "base") {
        Ok(stage) => {
            let users = users(stage);
            if users != [USER] {
                problems.push(Problem::at(
                    SHIPPED_DOCKERFILE,
                    format!("stage \"base\" sets the users {users:?}, want exactly {USER}"),
                ));
            }
            if !runs(stage, EXPOSE) {
                problems.push(Problem::at(
                    SHIPPED_DOCKERFILE,
                    format!("stage \"base\" does not set {EXPOSE}"),
                ));
            }
            let entrypoints = entrypoints(stage);
            if entrypoints != [ENTRYPOINT] {
                problems.push(Problem::at(
                    SHIPPED_DOCKERFILE,
                    format!(
                        "stage \"base\" sets the entrypoints {entrypoints:?}, want exactly \
                         {ENTRYPOINT}"
                    ),
                ));
            }
            let checks = health_checks(stage);
            let probes = matches!(checks.as_slice(), [check] if check.ends_with(HEALTHCHECK_CMD));
            if !probes {
                problems.push(Problem::at(
                    SHIPPED_DOCKERFILE,
                    format!(
                        "stage \"base\" sets the health checks {checks:?}, want exactly one that \
                         runs {HEALTHCHECK_CMD}"
                    ),
                ));
            }
        }
        Err(problem) => problems.push(problem),
    }
    problems
}

/// Every base is pinned by an explicit tag in one literal FROM, which Dependabot moves; not by
/// digest, on purpose (dhi.io rebuilds its tags too often), and every release build is
/// smoke-tested and scanned. A variable base, a missing tag or `latest` would leave the base
/// unreviewable. The two targets run on the one base stage, the prebuilt target with the
/// release asset as its binary, and the default target stays last.
#[test]
fn shipped_stages_are_pinned_and_share_the_base() {
    let problems = stage_problems(&shipped());
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// `content` with its first `from` replaced by `to`; `from` must be there, so an edit cannot
/// silently change nothing.
fn edited(content: &str, from: &str, to: &str) -> String {
    assert!(content.contains(from), "{from:?} is gone");
    content.replacen(from, to, 1)
}

/// `content` with every `from` replaced by `to`; `from` must be there `times` times, so the edit
/// reaches every target.
fn edited_all(content: &str, from: &str, to: &str, times: usize) -> String {
    assert_eq!(content.matches(from).count(), times, "{from:?}");
    content.replace(from, to)
}

/// `image` without its digest.
fn without_digest(image: &str) -> &str {
    image.split_once('@').map_or(image, |(tag, _)| tag)
}

/// A negative control of the frontend rule: each edit of the real Dockerfile breaks it, and exactly
/// one problem comes back.
#[test]
fn frontend_rule_refuses_each_edit() {
    let content = shipped();
    let edit = |from: &str, to: &str| edited(&content, from, to);

    let syntax = dockerfile::syntax(&content).expect("the shipped Dockerfile has a frontend");
    for (name, broken) in [
        (
            "a frontend by tag alone",
            edit(&syntax, without_digest(&syntax)),
        ),
        (
            "another frontend",
            edit("docker/dockerfile:", "example/dockerfile:"),
        ),
        ("no frontend", edit(&format!("# syntax={syntax}\n"), "")),
    ] {
        let problems = syntax_problems(SHIPPED_DOCKERFILE, &broken, true);
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
    }
}

/// The description label's line as both targets write it, up to the next label.
const DESCRIPTION_LINE: &str = "\torg.opencontainers.image.description=\"Gotify-compatible gateway that \
                                forwards notifications to Alertmanager\" \\\n\t";

/// An entrypoint that is not the gateway's, for the negative controls.
const MISSING_ENTRYPOINT: &str = r#"ENTRYPOINT ["/missing"]"#;

/// The created label's line as both targets write it.
const CREATED: &str = "\torg.opencontainers.image.created=\"${DATE}\" \\\n";

/// A negative control of the stage rules: each edit of the real Dockerfile breaks one rule, and
/// exactly one problem comes back.
#[test]
fn stage_rules_refuse_each_edit() {
    let content = shipped();
    let edit = |from: &str, to: &str| edited(&content, from, to);

    let stages = dockerfile::parse(&content).expect("the shipped Dockerfile parses");
    let base = named(&stages, "base").expect("a base stage").image.clone();
    let build = named(&stages, "build")
        .expect("a build stage")
        .image
        .clone();
    let repository = dockerfile::repository(&base);
    for (name, broken) in [
        (
            "a base by tag and digest",
            edit(&base, &format!("{base}{ANY_DIGEST}")),
        ),
        (
            "a base by digest alone",
            edit(&base, &format!("{repository}{ANY_DIGEST}")),
        ),
        ("a base without a tag", edit(&base, repository)),
        (
            "a base by latest",
            edit(&base, &format!("{repository}:latest")),
        ),
        (
            "a base from another repository",
            edit(&base, &base.replacen("dhi.io/static", "dhi.io/alpine", 1)),
        ),
        (
            "a build base by tag and digest",
            edit(&build, &format!("{build}{ANY_DIGEST}")),
        ),
        (
            "a variable base",
            edit(&format!("FROM {base}"), "FROM $BASE"),
        ),
        (
            "a stage after the default target",
            format!("{content}\nFROM base AS extra\n"),
        ),
        (
            "the prebuilt target on another stage",
            edit("FROM base AS prebuilt", "FROM build AS prebuilt"),
        ),
        (
            "a dist stage that is an image",
            edit("FROM scratch AS dist", &format!("FROM {base} AS dist")),
        ),
        (
            "the prebuilt binary from the build stage",
            edit(
                "COPY --from=dist --chmod=0755 gotilert-${TARGETOS}-${TARGETARCH}",
                "COPY --from=build --chmod=0755 /out/gotilert",
            ),
        ),
        (
            "the runtime binary elsewhere",
            edit(
                "COPY --from=build /out/gotilert /usr/local/bin/gotilert",
                "COPY --from=build /out/gotilert /gotilert",
            ),
        ),
        (
            "a prebuilt label of its own",
            edit(
                "org.opencontainers.image.title=\"gotilert\"",
                "org.opencontainers.image.title=\"prebuilt\"",
            ),
        ),
        (
            "a base from another registry",
            edit("FROM dhi.io/static:", "FROM docker.io/library/alpine:"),
        ),
        ("root", edit(USER, "USER 0:0")),
        (
            "no health check",
            edit(HEALTHCHECK_CMD, r#"CMD ["/usr/local/bin/gotilert"]"#),
        ),
        (
            "no entrypoint",
            edit(ENTRYPOINT, r#"CMD ["/usr/local/bin/gotilert"]"#),
        ),
    ] {
        assert_ne!(broken, content, "{name}: the edit changed nothing");
        let problems = stage_problems(&broken);
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
    }

    // A renamed default target is three problems: the stage list, and the runtime stage's base and
    // binary, which no stage holds any more.
    let problems = stage_problems(&edit("AS runtime", "AS final"));
    assert_eq!(problems.len(), 3, "a renamed stage: {}", report(&problems));
}

/// The negative control of the entrypoint rule, on copies of the real Dockerfile: the base without
/// its entrypoint or with a second one, and an entrypoint in either target that would override the
/// base's; each edit changes the file and is exactly one problem.
#[test]
fn entrypoint_rules_refuse_each_edit() {
    let content = shipped();
    let edit = |from: &str, to: &str| edited(&content, from, to);
    let after_binary = |copy: &str| edit(copy, &format!("{copy}\n{MISSING_ENTRYPOINT}"));
    for (name, broken) in [
        (
            "the base entrypoint removed",
            edit(&format!("{ENTRYPOINT}\n"), ""),
        ),
        (
            "a second base entrypoint",
            edit(
                &format!("{ENTRYPOINT}\n"),
                &format!("{ENTRYPOINT}\n{MISSING_ENTRYPOINT}\n"),
            ),
        ),
        (
            "an entrypoint in the prebuilt target",
            after_binary(BINARIES[0].1),
        ),
        (
            "an entrypoint in the runtime target",
            after_binary(BINARIES[1].1),
        ),
    ] {
        assert_ne!(broken, content, "{name}: the edit changed nothing");
        let problems = stage_problems(&broken);
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
        assert!(
            problems[0].message.contains("ENTRYPOINT"),
            "{name}: {}",
            report(&problems)
        );
    }
}

/// Go: `TestParseRejectsWhatTheAssertionsMustNotMiss`, the negative control for the reader: each
/// of these inputs has to come out as something the assertions above refuse.
#[test]
fn parse_rejects_what_the_assertions_must_not_miss() {
    let digest = "@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    for (name, image) in [
        ("a tag only", "dhi.io/static:20250419".to_owned()),
        (
            "a variable tag",
            format!("dhi.io/rust:${{RUST_LINE}}-debian13-dev{digest}"),
        ),
        ("a variable image", format!("$BASE{digest}")),
        (
            "a short digest",
            "dhi.io/static:20250419@sha256:0123".to_owned(),
        ),
        ("a digest with no tag", format!("dhi.io/static{digest}")),
        ("a stage name, not a ref", "build".to_owned()),
    ] {
        assert!(
            !dockerfile::digest_pinned(&image),
            "{name} ({image:?}) passes as digest-pinned"
        );
    }
    assert!(
        dockerfile::digest_pinned(&format!("dhi.io/static:20250419{digest}")),
        "a literal tag plus digest does not pass as digest-pinned"
    );

    for (name, image) in [
        ("no tag", "dhi.io/static".to_owned()),
        ("latest", "dhi.io/static:latest".to_owned()),
        (
            "a variable tag",
            "dhi.io/rust:${RUST_LINE}-debian13-dev".to_owned(),
        ),
        ("a variable image", "$BASE".to_owned()),
        (
            "a tag and a digest",
            format!("dhi.io/static:20250419{digest}"),
        ),
        ("a stage name, not a ref", "build".to_owned()),
    ] {
        assert!(
            !dockerfile::tag_pinned(&image),
            "{name} ({image:?}) passes as pinned by tag alone"
        );
    }
    assert!(
        dockerfile::tag_pinned("dhi.io/rust:1.98.1-debian13-dev"),
        "a literal tag does not pass as pinned by tag"
    );

    let stages =
        dockerfile::parse("FROM a:1 AS one\nRUN echo \\\n  two\n# note\nFROM b:2\nUSER 1:1\n")
            .expect("parse");
    assert!(
        stages.len() == 2
            && stages[0].name == "one"
            && stages[1].name.is_empty()
            && stages[0].joined() == "RUN echo two"
            && stages[1].joined() == "USER 1:1",
        "parsed {stages:?}"
    );

    for (name, content) in [
        ("no directive", "FROM a:1\n".to_owned()),
        (
            "after a comment",
            format!("# note\n# syntax=docker/dockerfile:1.7{digest}\n"),
        ),
        (
            "after a blank line",
            format!("\n# syntax=docker/dockerfile:1.7{digest}\n"),
        ),
        (
            "after an instruction",
            format!("FROM a:1\n# syntax=docker/dockerfile:1.7{digest}\n"),
        ),
        ("a directive with no value", "# syntax=\n".to_owned()),
    ] {
        let syntax = dockerfile::syntax(&content);
        assert!(
            syntax.is_none(),
            "{name}: read the syntax directive {syntax:?}, which BuildKit ignores"
        );
    }
    let syntax = dockerfile::syntax(&format!(
        "# check=error=true\n#Syntax = docker/dockerfile:1.7{digest}\n"
    ));
    assert_eq!(
        syntax,
        Some(format!("docker/dockerfile:1.7{digest}")),
        "a directive after another directive"
    );

    assert!(
        dockerfile::parse("FROM a:1\nRUN echo \\\n").is_err(),
        "a file ending inside a continuation parsed"
    );
}

/// What is wrong with the ignore file `content`: each of [`IGNORED`] must be one of its lines,
/// and no line may be an exception (`!pattern`). The last matching line wins, so an exception
/// after an entry (`!.env`, `!.env.example`) would put back into the context what the entry
/// keeps out, with the entry still there; none is needed, so none is allowed.
fn dockerignore_problems(content: &str) -> Vec<Problem> {
    let mut problems: Vec<Problem> = IGNORED
        .iter()
        .filter(|&&entry| !content.lines().any(|line| line.trim() == entry))
        .map(|entry| Problem::at(DOCKERIGNORE, format!("does not exclude {entry}")))
        .collect();
    problems.extend(
        content
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('!'))
            .map(|line| {
                Problem::at(
                    DOCKERIGNORE,
                    format!("re-includes {line:?}, which may undo an exclusion"),
                )
            }),
    );
    problems
}

/// Go: `TestDockerignoreIsAtTheContextRoot`. Every build sends the repository root (docker.mk's
/// `DOCKER_CONTEXT`, the release's `context: .`), and `BuildKit` filters it with the ignore file
/// beside the Dockerfile, which wins over a root `.dockerignore`; one anywhere else filters
/// nothing, so none may exist to mislead.
#[test]
fn the_context_is_filtered_beside_the_dockerfile() {
    let repo = meta::repo();
    let ignore = repo
        .try_read(DOCKERIGNORE)
        .unwrap_or_else(|problem| panic!("{problem}"));
    let mut problems = dockerignore_problems(&ignore);
    for &unread in UNREAD_DOCKERIGNORES {
        if repo.path(unread).exists() {
            problems.push(Problem::at(
                unread,
                format!("exists, and BuildKit reads {DOCKERIGNORE} instead"),
            ));
        }
    }
    let release = repo.read(RELEASE_WORKFLOW);
    if !release.contains("context: .\n")
        || !release.contains(&format!("file: {SHIPPED_DOCKERFILE}\n"))
    {
        problems.push(Problem::at(
            RELEASE_WORKFLOW,
            format!("does not build {SHIPPED_DOCKERFILE} with the repository root as the context"),
        ));
    }
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// A negative control of the ignore rule: each required entry dropped is one problem.
#[test]
fn dockerignore_rule_refuses_each_dropped_entry() {
    let ignore = meta::repo().read(DOCKERIGNORE);
    for entry in IGNORED {
        let line = format!("{entry}\n");
        let broken = ignore.lines().filter(|kept| kept.trim() != *entry).fold(
            String::new(),
            |mut kept, line| {
                kept.push_str(line);
                kept.push('\n');
                kept
            },
        );
        assert_ne!(broken, ignore, "{line:?} is not a line of {DOCKERIGNORE}");
        let problems = dockerignore_problems(&broken);
        assert_eq!(problems.len(), 1, "{entry}: {}", report(&problems));
    }
}

/// A negative control of the ignore rule: an exception appended to the real file, with every
/// required entry still a line, is one problem.
#[test]
fn dockerignore_rule_refuses_a_re_inclusion() {
    let ignore = meta::repo().read(DOCKERIGNORE);
    assert!(dockerignore_problems(&ignore).is_empty());
    for exception in ["!.env", "!.env.example", "!target/release"] {
        let broken = format!("{ignore}{exception}\n");
        let problems = dockerignore_problems(&broken);
        assert_eq!(problems.len(), 1, "{exception}: {}", report(&problems));
    }
}

/// What is wrong with the Dockerfiles `found` in the repository: exactly the shipped one.
fn dockerfile_problems(found: &[String]) -> Vec<Problem> {
    if found == [SHIPPED_DOCKERFILE] {
        Vec::new()
    } else {
        vec![Problem::at(
            SHIPPED_DOCKERFILE,
            format!("the repository holds the Dockerfiles {found:?}, want exactly this one"),
        )]
    }
}

/// Go: `TestShippedDockerfileIsTheOnlyOne`. A second Dockerfile would look shipped to every reader
/// and be built by nothing. Tracked and new files both count.
#[test]
fn shipped_dockerfile_is_the_only_one() {
    let found = meta::repo().tracked_or_new(&[":(glob)**/Dockerfile", ":(glob)**/*.Dockerfile"]);
    let problems = dockerfile_problems(&found);
    assert!(problems.is_empty(), "{}", report(&problems));

    for (name, found) in [
        ("none", Vec::new()),
        (
            "a second one",
            vec![SHIPPED_DOCKERFILE.to_owned(), "tools/Dockerfile".to_owned()],
        ),
        (
            "another one",
            vec!["deployments/docker/dev.Dockerfile".to_owned()],
        ),
    ] {
        assert_eq!(dockerfile_problems(&found).len(), 1, "{name}");
    }
}

/// A negative control of the posture rules: each edit of the real Dockerfile breaks one rule, and
/// exactly one problem comes back.
#[test]
fn posture_rules_refuse_each_edit() {
    let content = shipped();
    let edit = |from: &str, to: &str| edited(&content, from, to);

    for (name, broken) in [
        ("another port", edit(EXPOSE, "EXPOSE 8080")),
        (
            "a shell in the base",
            edit(USER, &format!("RUN true\n{USER}")),
        ),
        (
            "a fetch in the prebuilt target",
            edit(
                "COPY --from=dist",
                "ADD https://example.com/tool /usr/local/bin/tool\nCOPY --from=dist",
            ),
        ),
        (
            "a shell set in the runtime target",
            edit(
                "COPY --from=build /out/gotilert",
                "SHELL [\"/bin/sh\", \"-c\"]\nCOPY --from=build /out/gotilert",
            ),
        ),
        (
            "a label dropped from both targets",
            edited_all(&content, CREATED, "", 2),
        ),
        (
            "an unknown label on both targets",
            edited_all(
                &content,
                CREATED,
                &format!("{CREATED}\torg.opencontainers.image.vendor=\"someone\" \\\n"),
                2,
            ),
        ),
        (
            "another licence on both targets",
            edited_all(&content, "licenses=\"MIT\"", "licenses=\"Apache-2.0\"", 2),
        ),
        (
            "no description on either target",
            edited_all(&content, DESCRIPTION_LINE, "\t", 2),
        ),
        (
            "an empty description on both targets",
            edited_all(
                &content,
                DESCRIPTION_LINE,
                &format!("\t{DESCRIPTION}=\"\" \\\n\t"),
                2,
            ),
        ),
        (
            "root in the prebuilt target",
            edit("COPY --from=dist", "USER 0:0\nCOPY --from=dist"),
        ),
        (
            "root in the runtime target",
            edit(
                "COPY --from=build /out/gotilert",
                "USER 0:0\nCOPY --from=build /out/gotilert",
            ),
        ),
        (
            "root after the user in the base",
            edit(USER, &format!("{USER}\nUSER 0:0")),
        ),
        (
            "no health check in the prebuilt target",
            edit("COPY --from=dist", "HEALTHCHECK NONE\nCOPY --from=dist"),
        ),
        (
            "another health check in the runtime target",
            edit(
                "COPY --from=build /out/gotilert",
                "HEALTHCHECK CMD [\"/bin/true\"]\nCOPY --from=build /out/gotilert",
            ),
        ),
        (
            "no health check after the probe in the base",
            edit(ENTRYPOINT, &format!("HEALTHCHECK NONE\n{ENTRYPOINT}")),
        ),
    ] {
        let problems = stage_problems(&broken);
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
    }
}
