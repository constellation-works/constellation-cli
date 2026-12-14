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

A pull request targets `agent-main` and must pass `make ci` on Linux and
macOS in CI. Before handing a change over, run at least:

```sh
make ci-fast          # formatting, structure and source style, docs and standards
make ci-lint          # Clippy and cargo-deny
make test             # nextest and doctests
make goldens          # compare help and output from the built binary
npm test --prefix npm # npm wrapper unit tests
bash scripts/smoke-npm.sh "$PWD/target/debug/constellation"  # packed install smoke check
make ci               # run all gates
```

Both CI jobs in the Linux and macOS matrix run `make ci` followed by the
npm wrapper tests (`npm test --prefix npm`) and the packed install smoke
check (`bash scripts/smoke-npm.sh`), so run all three locally before handing
a change over.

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
