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

//! `scripts/check-license-headers.sh`, the always-run `check-license-headers` hook: the repository
//! passes it, and in scratch repositories it accepts each governed kind of file with the MIT header
//! and refuses a copy of a real file of each kind without it, with another holder, another licence
//! or the header past its window, while the make-common files, untracked files and ungoverned kinds
//! stay out of it. The Rust port
//! of `test/licenseheaders/licenseheaders_test.go`.

use std::path::Path;

use repo_meta::scratch::ScratchRepo;

const SCRIPT: &str = "scripts/check-license-headers.sh";

/// The MIT notice without comment markers, one line per element.
const NOTICE: &[&str] = &[
    "MIT License",
    "",
    "Copyright (c) 2026 Roberto Leinardi",
    "",
    "Permission is hereby granted, free of charge, to any person obtaining a copy",
    "of this software and associated documentation files (the \"Software\"), to deal",
    "in the Software without restriction, including without limitation the rights",
    "to use, copy, modify, merge, publish, distribute, sublicense, and/or sell",
    "copies of the Software, and to permit persons to whom the Software is",
    "furnished to do so, subject to the following conditions:",
    "",
    "The above copyright notice and this permission notice shall be included in all",
    "copies or substantial portions of the Software.",
    "",
    "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR",
    "IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,",
    "FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE",
    "AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER",
    "LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,",
    "OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE",
    "SOFTWARE.",
];
/// The index of the copyright line in [`NOTICE`].
const COPYRIGHT_LINE: usize = 2;
/// The Makefile the script reads `MK_COMMON_FILES` from.
const MAKEFILE: &str = "MK_COMMON_FILES := docker.mk help.mk\n";
/// Scratch files written but never added: the script reads tracked files only.
const UNTRACKED_PREFIX: &str = "untracked/";

/// A case: its name, the files of its scratch repository and whether the script must pass.
type Case<'name> = (&'name str, Vec<(&'name str, String)>, bool);

/// Runs each case and checks its outcome.
fn run_cases(cases: Vec<Case<'_>>) {
    for (name, files, pass) in cases {
        let (passed, output) = check(&files);
        assert_eq!(passed, pass, "{name}:\n{output}");
    }
}

/// The notice with line `index` replaced by `line`, or as it is.
fn notice(replace: Option<(usize, &str)>) -> Vec<&str> {
    let mut lines = NOTICE.to_vec();
    if let Some((index, line)) = replace {
        lines[index] = line;
    }
    lines
}

/// `lines` in a `/* */` block with " * " lines, the way every Rust file carries it.
fn block(lines: &[&str]) -> String {
    let body: String = lines.iter().fold(String::new(), |mut body, line| {
        body.push_str(format!(" * {line}").trim_end());
        body.push('\n');
        body
    });
    format!("/*\n{body} */\n")
}

/// `lines` as "#" comment lines: shell, Dockerfiles, the Makefile and .mk fragments.
fn hash(lines: &[&str]) -> String {
    let body: String = lines.iter().fold(String::new(), |mut body, line| {
        body.push_str(format!("# {line}").trim_end());
        body.push('\n');
        body
    });
    format!("#\n{body}#\n")
}

/// Runs the script in a scratch repository holding a headed Makefile (unless `files` has one) and
/// `files`, each tracked unless it is under [`UNTRACKED_PREFIX`]: whether it passed, and its
/// output.
fn check(files: &[(&str, String)]) -> (bool, String) {
    let scratch = ScratchRepo::new();
    let mut files = files.to_vec();
    if !files.iter().any(|(name, _)| *name == "Makefile") {
        files.push(("Makefile", format!("{}{MAKEFILE}", hash(NOTICE))));
    }
    for (name, content) in &files {
        scratch.write(name, content);
        if !name.starts_with(UNTRACKED_PREFIX) {
            scratch.git(&["add", "--", name]);
        }
    }
    scratch.run(Path::new(&meta::repo().path(SCRIPT)), &[])
}

/// Go: `TestRepositoryHeaders`. Under the commit hook the repository's own git environment names
/// the index being committed, which is the one to check.
#[test]
fn the_repository_has_its_headers() {
    #[expect(
        clippy::disallowed_methods,
        reason = "the meta-test runs the repository's own header check"
    )]
    let output = std::process::Command::new(meta::repo().path(SCRIPT))
        .current_dir(meta::repo().root())
        .output()
        .unwrap_or_else(|error| panic!("run {SCRIPT}: {error}"));
    assert!(
        output.status.success(),
        "the repository fails its own license header check:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Go: `TestHeaderCases`, with Rust files where the Go test had Go files: the accepted headers.
/// The refusals are [`real_files_with_a_broken_header_are_refused`]'s, on the repository's own
/// files.
#[test]
fn header_cases() {
    let rust = format!("{}\nfn main() {{}}\n", block(NOTICE));
    let headed = |replace| format!("{}fn main() {{}}\n", block(&notice(Some(replace))));
    run_cases(vec![
        (
            "a Rust file with the header",
            vec![("src/x.rs", rust.clone())],
            true,
        ),
        (
            "a year range",
            vec![(
                "src/x.rs",
                headed((COPYRIGHT_LINE, "Copyright (c) 2025-2026 Roberto Leinardi")),
            )],
            true,
        ),
    ]);
}

/// Go: `TestHeaderCases`, the other governed kinds with the header and the files the script
/// leaves alone.
#[test]
fn header_cases_by_kind() {
    let rust = format!("{}\nfn main() {{}}\n", block(NOTICE));
    // The notice's last required line is its fifteenth, so the block's sixteenth: 14 lines before
    // it put it on line 30, the last line of the window, and one more pushes it out.
    let filler = |lines: usize| format!("{}{rust}", "// filler\n".repeat(lines));
    let shell = format!("#!/usr/bin/env bash\n{}\necho ok\n", hash(NOTICE));
    run_cases(vec![
        (
            "a shell script with the header",
            vec![("scripts/a.sh", shell)],
            true,
        ),
        (
            "a Dockerfile with the header",
            vec![(
                "deployments/docker/Dockerfile",
                format!(
                    "# syntax=docker/dockerfile:1.7\n\n{}FROM scratch\n",
                    hash(NOTICE)
                ),
            )],
            true,
        ),
        (
            "a local make fragment with the header",
            vec![(".mk/local.mk", format!("{}x:\n", hash(NOTICE)))],
            true,
        ),
        (
            "the header ending on the window's last line",
            vec![("src/x.rs", filler(14))],
            true,
        ),
        (
            "an untracked file without a header",
            vec![("untracked/scratch.rs", "fn main() {}\n".to_owned())],
            true,
        ),
        (
            "the upstream make fragments",
            vec![
                (".mk/docker.mk", "x:\n".to_owned()),
                (".mk/help.mk", "y:\n".to_owned()),
            ],
            true,
        ),
        (
            "the bootstrap script",
            vec![("scripts/bootstrap-mk-common.sh", "#!/bin/sh\n".to_owned())],
            true,
        ),
        (
            "Markdown and YAML",
            vec![
                ("README.md", "# x\n".to_owned()),
                ("a.yaml", "a: 1\n".to_owned()),
            ],
            true,
        ),
    ]);
}
/// One real file of each governed kind: a Rust source, a shell script, the Dockerfile, the
/// Makefile and a repo-local make fragment.
const REAL_FILES: &[&str] = &[
    "src/main.rs",
    "scripts/check-license-headers.sh",
    "deployments/docker/Dockerfile",
    "Makefile",
    ".mk/verify.mk",
];

/// How many leading lines the script reads the header in.
const HEADER_WINDOW: usize = 30;
/// The repository's Makefile, which the script reads `MK_COMMON_FILES` from.
const REAL_MAKEFILE: &str = "Makefile";

/// `content` with the lines from its notice's first ("MIT License") to its last ("SOFTWARE.")
/// removed, the comment markers around them left as they are.
fn without_notice(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let text = |line: &str| {
        line.trim_start()
            .trim_start_matches(['#', '*'])
            .trim()
            .to_owned()
    };
    let start = lines
        .iter()
        .position(|line| text(line) == NOTICE[0])
        .unwrap_or_else(|| panic!("no {:?} line", NOTICE[0]));
    let end = start
        + lines[start..]
            .iter()
            .position(|line| text(line) == NOTICE[NOTICE.len() - 1])
            .unwrap_or_else(|| panic!("no {:?} line", NOTICE[NOTICE.len() - 1]));
    let mut kept: Vec<&str> = lines[..start].to_vec();
    kept.extend(&lines[end + 1..]);
    format!("{}\n", kept.join("\n"))
}

/// `content` with its first match of `pattern` replaced by `to`.
fn replaced(content: &str, pattern: &str, to: &str) -> String {
    repo_meta::pattern(pattern)
        .replacen(content, 1, to)
        .into_owned()
}

/// The line the notice's last required line ("THE SOFTWARE IS PROVIDED ...") is on, from 1.
fn last_required_line(content: &str) -> usize {
    content
        .lines()
        .position(|line| line.contains(NOTICE[14]))
        .unwrap_or_else(|| panic!("no {:?} line", NOTICE[14]))
        + 1
}

/// The negative controls, on scratch copies of one real file of each governed kind: the copy as it
/// is passes, and with its notice removed, the copyright of another holder or with no year,
/// another licence's notice, or the notice pushed one line past the window, it is refused.
#[test]
fn real_files_with_a_broken_header_are_refused() {
    let repo = meta::repo();
    let makefile = repo.read(REAL_MAKEFILE);
    for &file in REAL_FILES {
        let content = repo.read(file);
        // Prepended lines push the notice down; a shebang or a syntax directive keeps its place.
        let keeps_first = content.starts_with("#!") || content.starts_with("# syntax=");
        let filler = if Path::new(file)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
        {
            "// filler\n"
        } else {
            "# filler\n"
        };
        let pushed = |lines: usize| {
            let filler = filler.repeat(lines);
            match content.split_once('\n') {
                Some((first, rest)) if keeps_first => format!("{first}\n{filler}{rest}"),
                _ => format!("{filler}{content}"),
            }
        };
        let room = HEADER_WINDOW - last_required_line(&content);
        let copyright = r"Copyright \(c\) [0-9]{4}(-[0-9]{4})? Roberto Leinardi";
        for (case, copy, pass) in [
            ("as it is", content.clone(), true),
            ("on the window's last line", pushed(room), true),
            ("without its notice", without_notice(&content), false),
            (
                "of another holder",
                replaced(&content, copyright, "Copyright (c) 2026 Someone Else"),
                false,
            ),
            (
                "with no year",
                replaced(&content, copyright, "Copyright (c) Roberto Leinardi"),
                false,
            ),
            (
                "under another licence",
                replaced(&content, r"(?m)MIT License$", "Apache License"),
                false,
            ),
            ("past the window", pushed(room + 1), false),
        ] {
            if case != "as it is" {
                assert_ne!(copy, content, "{file} {case}: the edit changed nothing");
            }
            let mut files = vec![(file, copy)];
            if file != REAL_MAKEFILE {
                files.push((REAL_MAKEFILE, makefile.clone()));
            }
            let (passed, output) = check(&files);
            assert_eq!(passed, pass, "{file} {case}:\n{output}");
        }
    }
}
