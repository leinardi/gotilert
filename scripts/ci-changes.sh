#!/usr/bin/env bash
#
# MIT License
#
# Copyright (c) 2026 Roberto Leinardi
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the "Software"), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in all
# copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
# SOFTWARE.
#
# What a change can affect, for CI's changes job: the one place that decides which jobs may skip.
#
#   ci-changes.sh <event> <output-file> [<before-sha>]
#
# It appends exactly two lines to <output-file> ($GITHUB_OUTPUT in CI) and nothing else:
#
#   code=true|false  false only when every changed path is documentation (the docs allowlist
#                    below) and none is a dependency input: the build, test and image jobs
#                    cannot be affected.
#   deps=true|false  true when any changed path is an input of make rust-deny (the dependency
#                    graph, the cargo-deny configuration, the toolchain or the make logic): the
#                    advisories are checked.
#
# pull_request: the paths of the checked-out merge commit against its first parent, the base, so
# a re-run decides from the same commit. push: code=true (a push skips nothing but the audit), and
# deps from the pushed range, <before-sha> to HEAD, so a dependency change that reached main
# without a green pull request is still audited. Any other event (a manual dispatch): true and
# true.
#
# It fails closed: when the base commit is unavailable (no merge commit, a shallow history, a new
# branch, a force-push), the diff fails or it lists no path, it writes code=true and deps=true and
# warns. Diagnostics, warnings included, go to stdout and never to <output-file>. Both values are
# checked to be exactly a lowercase true or false before anything is written: GitHub expressions
# compare strings case-insensitively, so no other spelling may reach an output.
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || -z $1 || -z $2 ]]; then
  echo "usage: $0 <event> <output-file> [<before-sha>]" >&2
  exit 2
fi
event=$1
output=$2
before=${3-}

# Writes the decision, after checking both values.
emit() {
  local value
  for value in "$1" "$2"; do
    if [[ $value != true && $value != false ]]; then
      echo "::error::ci-changes: '${value}' is not true or false; nothing was written."
      exit 1
    fi
  done
  printf 'code=%s\ndeps=%s\n' "$1" "$2" >>"${output}"
  echo "ci-changes: ${event}: code=$1 deps=$2"
}

# Runs every check: the decision cannot be established.
fallback() {
  echo "::warning::ci-changes: $1; every check runs."
  emit true true
  exit 0
}

# An input of make rust-deny: the dependency graph at any depth (a manifest or lock file under
# docs/ is still one), the cargo-deny configuration, the toolchain that resolves the metadata,
# cargo's configuration, the make logic that defines and runs the target (the bootstrap runs before
# the snippets are included), and this decision and the workflow that runs it.
is_dependency_input() {
  case $1 in
    Cargo.toml | */Cargo.toml | Cargo.lock | */Cargo.lock) return 0 ;;
    deny.toml | rust-toolchain.toml | Makefile | .mk/* | .cargo/*) return 0 ;;
    scripts/bootstrap-mk-common.sh | scripts/ci-changes.sh | .github/workflows/ci.yaml) return 0 ;;
  esac
  return 1
}

# Documentation nothing in the build, the tests or the image reads. A path added here must not be
# read by src/, tests/, meta/, the Makefile or the Dockerfile.
is_documentation() {
  case $1 in
    docs/* | *.md | .agents/* | .serena/* | LICENSE | .coderabbit.yaml) return 0 ;;
  esac
  return 1
}

# The paths changed between $1 and HEAD, NUL-delimited, both ends of a move listed.
list=$(mktemp)
trap 'rm -f "${list}"' EXIT

# Classifies the paths in ${list}: sets code and deps.
classify() {
  local path count=0
  code=false
  deps=false
  while IFS= read -r -d '' path; do
    count=$((count + 1))
    if is_dependency_input "${path}"; then
      code=true
      deps=true
    elif ! is_documentation "${path}"; then
      code=true
    fi
  done <"${list}"
  if ((count == 0)); then
    fallback "the diff lists no path"
  fi
  echo "ci-changes: ${count} changed path(s)"
}

diff_from() {
  if ! git diff -z --no-renames --name-only "$1" HEAD -- >"${list}"; then
    fallback "git diff $1 HEAD failed"
  fi
}

case ${event} in
  pull_request)
    if ! git rev-parse --verify --quiet 'HEAD^2^{commit}' >/dev/null; then
      fallback "HEAD is not a merge commit with its parents in the history"
    fi
    diff_from 'HEAD^1'
    classify
    emit "${code}" "${deps}"
    ;;
  push)
    if [[ ! ${before} =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ || ${before} =~ ^0+$ ]]; then
      fallback "the push has no usable before commit ('${before}')"
    fi
    if ! git cat-file -e "${before}^{commit}" 2>/dev/null; then
      if ! git fetch --quiet --no-tags --depth=1 origin "${before}"; then
        fallback "the before commit ${before} cannot be fetched"
      fi
      if ! git cat-file -e "${before}^{commit}" 2>/dev/null; then
        fallback "the before commit ${before} is not in the history after the fetch"
      fi
    fi
    diff_from "${before}"
    classify
    emit true "${deps}"
    ;;
  *)
    emit true true
    ;;
esac
