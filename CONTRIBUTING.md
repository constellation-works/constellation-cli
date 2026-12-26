---
type: guide
summary: How to set up a checkout of constellation, the checks a change must pass, and how agents may work on it.
reader: a contributor preparing a change for review
question: what setup, checks and agent rules should I follow?
created_date: 2026-11-22
updated_date: 2026-12-15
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

A pull request targets `agent-main` and must pass CI. Linux runs on every eligible open pull request. The pull-request `changes` classifier may skip macOS for a portable diff: Markdown at the repository root, under `docs/` or directly in `npm/`, or pure Rust under `crates/` in a `*-core` crate's `src/app/` or `src/format/` directory, under `crates/cw-base/src/`, or in a crate's `tests/` or `src/tests/` directory, with no risky path or content tokens on either side. Classification uncertainty keeps macOS.

An `agent-main` push cannot use the pull-request portability rule. Docs-only coverage applies only when all files and both diff versions meet `.github/ci_docs.py`'s allowlist and the previous tip has a successful push run of this workflow.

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
| Pull request, other diff, portable | Full checks | Skipped | `make msrv` |
| Pull request, other diff, nonportable or uncertain | Full checks | Full checks | `make msrv` |
| `agent-main` push, docs-only allowlist and prior workflow success | `make docs-check standards-check private-task-ids` | Skipped | Skipped |
| `agent-main` push, any other diff | Full checks | Full checks | `make msrv` |

The commands listed above are the local pre-handoff checklist, not a
prediction of which remote jobs CI will select: run all of them locally
before handing a change over even when you expect CI to run only the prose
checks.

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
