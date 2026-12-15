---
type: guide
summary: How to set up a checkout of constellation, the checks a change must pass, and how agents may work on it.
created_date: 2026-11-22
updated_date: 2026-11-25
---

# Contributing

## Setup

Install Rust through rustup, Git, Make, Python 3, `jq` (the
dependency-direction gate reads `cargo metadata` with it) and Node.js.
Rustup installs
the toolchain that [`rust-toolchain.toml`](rust-toolchain.toml) pins, with
rustfmt and Clippy. The [CI workflow](.github/workflows/ci.yml) reads that
pin and pins the cargo-deny and cargo-nextest versions. It runs the npm
gates on Node.js 26.14.0 (the package itself requires Node.js 18 or later).

## Required checks

A pull request targets `agent-main` and must pass CI. CI runs two separate
jobs, `ci (ubuntu-latest)` and `ci (macos-latest)`. The Linux job always runs
on an eligible open pull request; the macOS job runs as well unless the
`changes` classifier reports the diff `portable=true`. The portable detector
runs only on pull requests. On a pull request, only a fully portable diff
skips macOS: Markdown docs, or pure core-module and test Rust with no risky
path or content tokens (OS names, processes, filesystem access, `unsafe`, and
the rest of the classifier's list) on either side of the diff. Any other
change, and any classification uncertainty, keeps macOS coverage. An
`agent-main` push has no portable detector: it reports `portable=true` only
when it is a covered prose push (see below), so every other push keeps macOS
coverage.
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

What remote CI actually runs depends on the event and the diff. A proven
prose-only change — a pull request, or an `agent-main` push whose previous tip
already has a successful push run of the same workflow, with every file and
both sides of every change inside the prose allowlist (`.github/ci_docs.py`) —
runs only `make docs-check standards-check private-task-ids` on the Linux job
(`ci (ubuntu-latest)`); the toolchain install, `make ci`, npm wrapper tests
(`npm test --prefix npm`) and packed install smoke check
(`bash scripts/smoke-npm.sh`) steps are gated off, and the macOS
(`ci (macos-latest)`) and MSRV jobs are skipped. A pull request with any other
diff runs the full Linux checks — `make ci` followed by the npm wrapper tests
and the packed install smoke check — plus the MSRV job, and the macOS job as
well unless the portable detector reports the diff `portable=true`. An
`agent-main` push with any other diff runs the same full Linux checks and the
MSRV job, and the macOS job too: a push never reaches the portable detector,
so a README-only push, or a design-only push without a successful previous
run, keeps macOS coverage even when the same change would be portable in a
pull request.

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
