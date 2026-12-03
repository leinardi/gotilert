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
//! and refuses it without, with another holder, another licence or the header past its window,
//! while the make-common files, untracked files and ungoverned kinds stay out of it. The Rust port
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

/// Go: `TestHeaderCases`, with Rust files where the Go test had Go files.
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
            "a Rust file without a header",
            vec![("src/x.rs", "fn main() {}\n".to_owned())],
            false,
        ),
        (
            "a year range",
            vec![(
                "src/x.rs",
                headed((COPYRIGHT_LINE, "Copyright (c) 2025-2026 Roberto Leinardi")),
            )],
            true,
        ),
        (
            "another copyright holder",
            vec![(
                "src/x.rs",
                headed((COPYRIGHT_LINE, "Copyright (c) 2026 Someone Else")),
            )],
            false,
        ),
        (
            "a copyright with no year",
            vec![(
                "src/x.rs",
                headed((COPYRIGHT_LINE, "Copyright (c) Roberto Leinardi")),
            )],
            false,
        ),
        (
            "another licence's notice",
            vec![("src/x.rs", headed((0, "Apache License")))],
            false,
        ),
    ]);
}

/// Go: `TestHeaderCases`, the other governed kinds and the files the script leaves alone.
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
            "a shell script without a header",
            vec![("scripts/a.sh", "#!/usr/bin/env bash\necho\n".to_owned())],
            false,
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
            "a Dockerfile without a header",
            vec![("deployments/docker/Dockerfile", "FROM scratch\n".to_owned())],
            false,
        ),
        (
            "a local make fragment with the header",
            vec![(".mk/local.mk", format!("{}x:\n", hash(NOTICE)))],
            true,
        ),
        (
            "a local make fragment without",
            vec![(".mk/local.mk", "x:\n".to_owned())],
            false,
        ),
        (
            "a Makefile without a header",
            vec![("Makefile", MAKEFILE.to_owned())],
            false,
        ),
        (
            "the header ending on the window's last line",
            vec![("src/x.rs", filler(14))],
            true,
        ),
        (
            "the header ending past the window",
            vec![("src/x.rs", filler(15))],
            false,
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
