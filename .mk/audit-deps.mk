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

ifndef MK_LOCAL_AUDIT_DEPS_INCLUDED
MK_LOCAL_AUDIT_DEPS_INCLUDED := 1

# Local snippet (NOT part of make-common): check the dependencies this repository ships against
# known vulnerabilities, with the tool the Go ecosystem publishes.
#
# What this is and is not. govulncheck is source-aware: it reports a vulnerable module only when
# the build actually reaches the affected symbol, so it answers "is this repository exposed", not
# "does a vulnerable version appear in the graph".
#
# It runs with -test, so the test packages count as entry points too: a dependency reached only
# from a test (a test helper, a meta-test under test/) is scanned like one the binary ships.
#
# It needs the network, and govulncheck over every package is too slow to run on every Go change.
# This target is the one that is run deliberately, whenever go.mod or go.sum change.
#
# The version is pinned so two runs mean the same thing. Bump it deliberately.

GOVULNCHECK_VERSION ?= v1.8.0
GOVULNCHECK        ?= golang.org/x/vuln/cmd/govulncheck@$(GOVULNCHECK_VERSION)

.PHONY: audit-deps
audit-deps: audit-deps-go ## Scan Go dependencies for known vulnerabilities (network required)

.PHONY: audit-deps-go
audit-deps-go: ## Run the pinned govulncheck over every Go package
	$(GO) run $(GOVULNCHECK) -test ./...

# The Rust port's dependencies against the RustSec advisory database, with cargo-deny as configured
# in deny.toml. Kept out of audit-deps until the cutover: the release's audit job and the weekly
# scan run audit-deps with Go alone set up, and the rust CI job and the cargo-deny hook already run
# the full cargo-deny check on every pull request and every dependency change. Not reachability-aware: any advisory against a crate in the graph counts, which is
# why every ignore in deny.toml carries a reason. RUST_DENY_ARGS (--workspace): the root is a
# package as well as the workspace, and cargo-deny would otherwise check its graph alone. CARGO and
# RUST_DENY_ARGS come from make-common's rust.mk.
.PHONY: audit-deps-rust
audit-deps-rust: ## Check every Rust dependency against the RustSec advisories (cargo-deny; network required)
	$(CARGO) deny $(RUST_DENY_ARGS) check advisories

endif  # MK_LOCAL_AUDIT_DEPS_INCLUDED
