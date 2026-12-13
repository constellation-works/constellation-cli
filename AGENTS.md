# constellation — agent guide

Loaded as both `AGENTS.md` and `CLAUDE.md` (a symlink). constellation: <one line — what it does and for whom>. Generated from the constellation Rust CLI template, version 57, kind `cli-bare` (recorded in `template.toml`).

## Starting a project from this template

Keep the architecture from the first command, even when the entire first feature would fit in one file. Replace the example domain in place. Follow a command from `main` and the CLI handler through the kit's chokepoint and the core app to the store's record repositories. Use the shared kit for infrastructure and carry the dependency checks and tests into the new project. Keep this guidance when you update the project name and description.

This structure comes from growing Scribe and Orbit. Moving file access, queries and application rules out of handlers after more commands depend on them costs repeated refactors across projects. Starting with the boundaries in place gives the second feature an example it can follow.

Before the first commit, trace one real command against [ARCHITECTURE.md](ARCHITECTURE.md) and run the template gates. The upstream template evolves. Use the integrated revision you generated from as the baseline and check its design decisions when a layout is in transition.

## Rules and gates

Read and follow the [detailed agent rules](docs/agent-rules.md), including
architecture boundaries, testing, documentation, branching and handoff.
Work only on authorized scope; a PR request never authorizes merging.
Do not edit `CHANGELOG.md` during tasks.

Before review, run `make ci-fast`, `make ci-lint` and `make goldens`.
After an intended help or output change, run `make goldens UPDATE=1` and
review the contract diff.
`make ci` runs all checks in Linux and macOS CI.

<!-- canon:begin -->
<!-- Managed by canon sync; edits inside this block are overwritten. -->
## Standards from the constellation canon

This repository adopts these standards from the `constellation` canon, vendored read-only in `docs/standards/` (each a directory: `STD-nn.md` holds the rules, `why.md` and `checks.md` the reasons and gates):

- `STD-01@6` — [STD-01.md](docs/standards/STD-01-cli-surface/STD-01.md): CLI surface — command grammar, inputs and effects, output modes, errors, help, and golden-tested public surfaces
- `STD-02@14` — [STD-02.md](docs/standards/STD-02-architecture-and-errors/STD-02.md): Architecture and errors — layering, boundaries, typed errors, failure semantics, idiom and naming, logging, and test…
- `STD-03@3` — [STD-03.md](docs/standards/STD-03-concurrency-and-process-safety/STD-03.md): Concurrency and process safety — locks, channels, durable writes, state evolution, subprocess lifecycles, destructive…
- `STD-04@3` — [STD-04.md](docs/standards/STD-04-testing-and-verification/STD-04.md): Testing and verification — test design, hermetic tests, honest gates, docs as contracts, and evidence-based…
- `STD-05@1` — [STD-05.md](docs/standards/STD-05-security-boundaries/STD-05.md): Security boundaries — authority, filesystem containment, child environments, redaction, local network surfaces, supply…
- `STD-06@6` — [STD-06.md](docs/standards/STD-06-design-docs-and-feature-tracking/STD-06.md): Design docs and feature tracking — one folder per feature, a delivery stage separate from doc approval, a generated…
- `STD-08@4` — [STD-08.md](docs/standards/STD-08-economy/STD-08.md): Economy — bounded agent context, delta-only records, one channel per ask, bookkeeping off the page, one-line errors…
- `STD-09@6` — [STD-09.md](docs/standards/STD-09-project-docs/STD-09.md): Project docs — a shared structure for the README and common repository documentation
- `STD-11@6` — [STD-11.md](docs/standards/STD-11-agent-context/STD-11.md): Agent context files — skills and instruction files loaded by an agent harness
- `STD-12@10` — [STD-12.md](docs/standards/STD-12-source-style/STD-12.md): Language and source style — names, layout and idiom, as a common core with one subgroup per language

Follow them; they are normative. To deviate from a rule, record a decision in this repository's design docs citing `STD-nn@<version> §Rn` and list it under `[[adopt.deviation]]` in `canon.toml`; never edit `docs/standards/` (`sh docs/standards/check.sh` enforces this).
Reviewers check every change against the adopted standards and report violations as `STD-nn §Rn` with file:line evidence.
If a vendored standards file is wrong, attach a patch for the canon to the task and stop; never sync from a local canon clone.
Profile: [cli, rust, service, stateful, ui]
Principles v1: [principles/principles.md](docs/standards/principles/principles.md)
<!-- canon:end -->
