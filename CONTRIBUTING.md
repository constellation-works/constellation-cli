---
type: guide
summary: How to set up a checkout of constellation, the checks a change must pass, and how agents may work on it.
reader: a contributor preparing a change for review
question: what setup, checks and agent rules should I follow?
created_date: 2026-11-22
updated_date: 2026-12-30
---

# Contributing

Prepare a change by setting up the checkout, running the required checks, and following the agent rules when using an agent.

## Setup

Install Rust through rustup, Git, Make, Python 3, `jq` (the
dependency-direction gate reads `cargo metadata` with it) and Node.js.
Rustup installs
the toolchain that [`rust-toolchain.toml`](rust-toolchain.toml) pins, with
rustfmt and Clippy. The [CI workflow](.github/workflows/ci.yml) reads that
pin and pins the cargo-deny and cargo-nextest versions. It runs the npm
gates on Node.js 26.14.0 (the package itself requires Node.js 18 or later).

## Required checks

A pull request targets `agent-main` and must pass CI. Linux runs on every eligible open pull request, and `ci (ubuntu-latest)` and `msrv` are the required checks on `agent-main`.

Because macOS runners are scarce, the project owner decided on 30 December 2026 (under `STD-04` R32) to run `ci (macos-latest)` only on request and before a release: it is not a required check on `agent-main`, it reports as skipped on ordinary pull requests and branch pushes (`agent-main`, `main`) regardless of portability, and the fallback to full checks does not apply to it. Before pushing a release tag, manually dispatch [`ci.yml`](.github/workflows/ci.yml) on the exact integrated release commit, confirm the run's `headSha` matches that commit, and wait for `ci (macos-latest)` to pass; a skipped run never counts (see [`RELEASING.md`](RELEASING.md)). A public release tag push (`refs/tags/v*`) also triggers a separate release-time CI run via [`release.yml`](.github/workflows/release.yml)'s `workflow_call`. For pull request checks, add the `mac-ci` label (read on `opened`, `synchronize`, or `reopened`). Adding `mac-ci` does not itself trigger a run: `pull_request` does not fire on `labeled`, so the label takes effect on the next push or reopen.

The `changes` job no longer gates macOS. Its docs-only result selects the Linux shortcut and the MSRV job in the table below: docs-only coverage applies on a pull request when all files and both diff versions meet `.github/ci_docs.py`'s allowlist, and on an `agent-main` push only when that allowlist holds and the previous tip has a successful push run of this workflow.

Before handing a change over, run at least:

```sh
make ci-fast          # formatting, structure and source style, docs and standards
make ci-lint          # Clippy and cargo-deny
make test             # nextest and doctests
make goldens          # compare help and output from the built binary
npm test --prefix npm # npm wrapper unit tests
bash scripts/smoke-npm.sh "$PWD/target/debug/constellation"  # packed install smoke check
make ci               # run all gates
```

The full checks are `make ci`, `npm test --prefix npm` and `bash scripts/smoke-npm.sh "$PWD/target/debug/constellation"`; the MSRV job runs `make msrv`.

| Event and diff | `ci (ubuntu-latest)` | `ci (macos-latest)` | MSRV |
| --- | --- | --- | --- |
| Pull request, docs-only allowlist | `make docs-check standards-check private-task-ids` | Skipped | Skipped |
| Pull request, other diff | Full checks | Skipped | `make msrv` |
| Pull request carrying the `mac-ci` label, any diff | Same as its diff row above | Full checks | Same as its diff row above |
| `agent-main` push, docs-only allowlist and prior workflow success | `make docs-check standards-check private-task-ids` | Skipped | Skipped |
| `agent-main` push, any other diff | Full checks | Skipped | `make msrv` |
| `main` push, any diff | Full checks | Skipped | `make msrv` |
| Manual `workflow_dispatch` | Full checks | Full checks | `make msrv` |
| Release tag push (`refs/tags/v*` via `release.yml`) | Full checks | Full checks | `make msrv` |

The commands listed above are the local pre-handoff checklist, not a
prediction of which remote jobs CI will select: run all of them locally
before handing a change over even when you expect CI to run only the prose
checks.

The documentation check caps new or growing guide paragraphs at 80 visible
words. CI compares against the pull request base or the previous push tip.
Locally the comparison starts at `HEAD`. Set `DOCS_BASE` to a base ref when
running `make docs-check` to include committed edits.

After an intended help or output change, run `make goldens UPDATE=1`
and review the diff. After a design stage or next step changes, run
`make feature-board` and include the updated board. After adding,
removing or re-summarizing a document, run `make doc-index` and include
the updated [index](docs/INDEX.md).

The [architecture](ARCHITECTURE.md) describes the layers. Copy the
appropriate design scaffold from [the design conventions](docs/design/CONVENTIONS.md)
when a new feature needs a design.

Locally, the Makefile warns about missing cargo-deny and cargo-nextest and
uses plain Cargo tests when nextest is unavailable. CI requires both tools.

## Using agents

Coding agents may write and review changes here. The
[agent guide](AGENTS.md) (also `CLAUDE.md`) is their brief: the rules a
change follows, the branch rules, and the gates. A change made with an
agent meets the same checks and review as any other, and a person decides
what merges: neither an implementation request nor a passing PR authorizes
an agent to merge. Agents never put an internal task or record id in help,
messages or a public document.
