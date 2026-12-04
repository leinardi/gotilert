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

//! The shared lint set is declared once, in the root `[workspace.lints]`, and a package only obeys
//! it when its own manifest opts in: `[lints]` is not inherited by workspace members. A member that
//! forgets `[lints] workspace = true` builds and passes clippy with the default lints, silently.
//! The check is `repo_meta::workspace::lint_opt_in`; the negative controls run it on scratch
//! repositories holding altered copies of the real manifests.

use repo_meta::scratch::ScratchRepo;
use repo_meta::workspace::lint_opt_in;
use repo_meta::{report, strings};

/// The root manifest declares `[workspace.lints.rust]` and `[workspace.lints.clippy]`, lists its
/// members explicitly (no glob), and every member declares `[lints] workspace = true`.
#[test]
fn every_workspace_member_opts_into_the_workspace_lints() {
    let problems = lint_opt_in(&meta::repo(), None);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// `content` with `from` replaced by `to`; `from` must be there exactly once, so an edit cannot
/// silently change nothing.
fn edited(content: &str, from: &str, to: &str) -> String {
    assert_eq!(content.matches(from).count(), 1, "{from:?}");
    content.replacen(from, to, 1)
}

/// `content` without the text from `start` up to, not including, `end`.
fn cut(content: &str, start: &str, end: &str) -> String {
    let from = content
        .find(start)
        .unwrap_or_else(|| panic!("{start:?} is gone"));
    let to = from
        + content[from..]
            .find(end)
            .unwrap_or_else(|| panic!("{end:?} does not follow {start:?}"));
    edited(content, &content[from..to], "")
}

/// The lint opt-in of a scratch workspace whose root manifest is `root` and whose `meta` member's
/// is `member`.
fn scratch_problems(root: &str, member: &str) -> Vec<String> {
    let scratch = ScratchRepo::new();
    scratch.write("Cargo.toml", root);
    scratch.write("meta/Cargo.toml", member);
    strings(&lint_opt_in(&scratch.repo(), None))
}

/// The negative controls, on copies of the real root and member manifests in a scratch workspace:
/// each edit breaks one rule, and the unedited copies pass.
#[test]
fn lint_opt_in_rejects_each_escape() {
    let repo = meta::repo();
    let (root, member) = (repo.read("Cargo.toml"), repo.read("meta/Cargo.toml"));
    assert_eq!(scratch_problems(&root, &member), Vec::<String>::new());
    let opt_in = "[lints]\nworkspace = true\n";
    let after_lints = "\n# Dependency conventions";
    for (name, root, member, want) in [
        (
            "a member without the opt-in",
            root.clone(),
            edited(&member, opt_in, ""),
            "meta/Cargo.toml",
        ),
        (
            "the root package without the opt-in",
            edited(&root, opt_in, ""),
            member.clone(),
            "Cargo.toml",
        ),
        (
            "a glob member",
            edited(
                &root,
                "members = [\".\", \"meta\"]",
                "members = [\".\", \"crates/*\"]",
            ),
            member.clone(),
            "is a glob",
        ),
        (
            "no clippy lints",
            cut(&root, "[workspace.lints.clippy]\n", after_lints),
            member.clone(),
            "[workspace.lints.clippy] is missing",
        ),
        (
            "no workspace lints",
            cut(&root, "[workspace.lints.rust]\n", after_lints),
            member.clone(),
            "no [workspace.lints] table",
        ),
    ] {
        let problems = scratch_problems(&root, &member);
        assert!(
            problems.iter().any(|problem| problem.contains(want)),
            "{name}: want a problem containing {want:?}, got {problems:?}"
        );
    }
}
