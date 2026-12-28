---
title: Kit — Decisions
owner: claude
created_date: 2026-11-27
updated_date: 2026-12-28
last_validated: 2026-11-27
status: Accepted
feature: kit
doc_role: decisions
type: design
summary: Each standard deviation and each rule left unexercised that the code and gate scripts of every kind of copy still carry, moved here from the example's decisions so that no kind loses the record.
tags: [kit, decisions]
paths: ["Makefile", "scripts/**", "crates/**"]
related_features: [kit]
---

# Kit — Decisions

Record a deviation here when the code or the gate script that carries it ships
in more than one kind of copy. A decision about the crates sits in a crates
region, which the `workspace` kind drops; the other decisions reach every kind.
A deviation that only the example carries stays in the example's decisions.
`scripts/check-template.py` holds each title below to the kinds that carry it.
See [CONVENTIONS.md §3](../CONVENTIONS.md#3-what-earns-a-decision-entry) for
the admission rule and the required `Cost:` line.

## Missing gate tools warn locally and fail in CI

**Recorded:** 2026-09
**Code anchors:** `Makefile` `missing_tool`, `test`, `goldens`, `deny`, `ci-fast`

### Context

STD-04@2 §R10 says a gate whose tool is missing fails, and §R12 puts every
parity check CI runs into the fast local gate, except those that need a
build. `cargo-nextest` (per-test timeouts, `--no-tests=fail`) and
`cargo-deny` are not installed everywhere a copy of this template is built.

### Decision

Deviation from STD-04@2 §R10 for local runs only: without `cargo-deny` the
supply-chain check is skipped, and without `cargo-nextest` the tests run
under `cargo test`, each with a warning naming the install command. Under
`CI=true` (set by GitHub Actions) either missing tool fails the gate, and CI
installs both at pinned versions. `ci-fast` runs formatting, the structure
checks, `standards-check` and the documentation checks (`docs-check`). Two checks stay out of it under STD-04@2 §R12
because they need a build: the help and output goldens (`make goldens`) and
Cargo.lock freshness (`--locked` on every cargo build).

### Consequences

- A fresh clone passes `make ci` with only cargo installed, and CI cannot
  pass with a gate missing.
- Cost: a local green `make ci` without those tools is weaker than CI's.

## standards-check warns locally and fails in CI

**Recorded:** 2026-09
**Code anchors:** `Makefile` `standards-check`; `.github/workflows/ci.yml` `STANDARDS_STRICT`

### Context

The adopted standards are vendored into `docs/standards/` by the
constellation's `sync-standards.sh`, which may run after the repository is
created. A fresh copy must still pass `make ci`, but a real project whose
standards were never vendored should not pass CI. STD-04@2 §R10 asks a gate
whose tool is missing to fail.

### Decision

Deviation from STD-04@2 §R10 for local runs only: without
`docs/standards/check.sh`, `make standards-check` prints a warning and the
command to run, and exits 0 — unless `STANDARDS_STRICT=1`, which CI sets, and
then it fails.

### Consequences

- The template and a just-created project pass `make ci` locally.
- Cost: a local `make ci` can pass while CI fails, until the standards are
  vendored.

## The vendored standards carry no project frontmatter

**Recorded:** 2026-11-25
**Code anchors:** `scripts/check-doc-frontmatter.py::documents`

### Context

STD-09@4 §R15 asks every Markdown document under `docs/` to open with
`type` and `summary`, and §R29 asks each such document for `created_date`
and `updated_date`. The vendored standards under `docs/standards/` are
Markdown under `docs/`, and most of them carry no such frontmatter (the
`STD-nn.md` files carry the canon's own). STD-09 also says an adopting repo
never edits its vendored copy, and `docs/standards/check.sh` fails on any
byte changed there.

### Decision

Deviation from STD-09@4 §R15 and §R29 for `docs/standards/` only:
`scripts/check-doc-frontmatter.py` skips the directory, and the template
adds no frontmatter to it. The alternative, adding frontmatter to the
vendored files, breaks the vendoring check and the rule never to edit them.

### Consequences

- Every other document under `docs/` is held to both rules.
- Cost: the vendored files stay outside the frontmatter check until the
  canon either carries the frontmatter itself or exempts vendored copies.

## Branch cleanup removes worktrees and branches without an ownership check

**Recorded:** 2026-12
**Code anchors:** `scripts/cleanup-branches.sh`; `Makefile` `cleanup-branches`
**Principles:** CP-1 over CP-4, because unsaved work is saved as
patches and archives and unmerged tips are pinned before removal;
CP-8, because the missing owner record is carried as a dated deviation
with an owner-record repair due by 2027-01-31.

### Context

STD-03@3 §R29 says code that deletes must first establish positively that it
owns the target and that the target holds nothing unrecoverable, and that
ownership comes from recorded provenance, never from a location or a name.
`make cleanup-branches` clears the linked worktrees and local branches that
finished runs leave behind. The script is Canon's.

Without `CONFIRM=1` it lists what it would remove, marks among others dirty,
ignored-file, unmerged, locked and unreadable items, and changes nothing. With
`CONFIRM=1` it saves uncommitted changes as patches and the files Git ignores as
an archive beside them, and pins unmerged tips under `refs/cleanup-backups/`,
before it removes anything. A directory tagged as build output is named and not
saved. It reads each target's registration again just before the removal, and
keeps and reports what it cannot read or save, among others a locked worktree, a
worktree with edits to tracked files that Git is told to hide, and a worktree
whose submodules hold unsaved work.

### Decision

Deviation from STD-03@3 §R29 for `make cleanup-branches CONFIRM=1`, approved
2026-12-27, repair by 2027-01-31: nothing records who made a worktree or a
branch, so every one outside the kept set is selected: all but the primary and
invoking checkouts, `main`, `agent-main` and the branches those trees check
out. Until the repair, the operator who read the list and passes `CONFIRM=1`
stands in for the record.

The repair is an owner record written when a worktree is made. No tool that
makes them here writes one yet.

### Consequences

- Read the list before `CONFIRM=1`. Do not run it on a host where an Orbit drain
  is in progress: it would remove live worktrees.
- Cost: patches, archives of ignored files, which can hold a local secret, and
  pinned refs stay until somebody deletes them.

## Environment settings fall back rather than refuse

**Recorded:** 2026-09
**Code anchors:** the kit's `cw_cli::Terminal::decide` and `cw_cli::Logging::from_env`; `crates/constellation/src/lib.rs::run`

### Context

STD-02@11 §R28 refuses a bad configuration value at load, naming the key.
STD-01@4 §R8 requires an unrecognized output-format variable to fall back
to `auto`, so one exported typo does not break every command in a shell.
The log filter is a side channel (STD-02@11 §R31).

### Decision

Deviation from STD-02@11 §R28 for the environment: an unrecognized
`CONSTELLATION_FORMAT` means `auto`, and a `CONSTELLATION_LOG` that does not parse is
reported once on stderr and replaced by `warn`. Command-line values are
validated when parsed (a numeric bound, a non-blank text) and refused as
usage errors naming the flag.

### Consequences

- A stray variable never stops a command.
- Cost: an unrecognized `CONSTELLATION_FORMAT` gives no warning, by STD-01's
  rule.

## Usage errors keep clap's tips and usage line

**Recorded:** 2026-09
**Code anchors:** `crates/constellation/src/output/common/error.rs::finish_parse_error`

### Context

STD-01@7 §R40 asks an error shown to a reader to say in one plain line what
failed, why and the next step. clap's usage errors are an `error:` line
followed by a tip or did-you-mean suggestion, the usage line and a pointer to
`--help`. STD-01@7 §R19 allows exactly this multi-line rendering for the
form of the error; STD-01 §R40 still reads it as more than one line.

### Decision

Deviation from STD-01@7 §R40: human usage errors retain clap's tips and
usage line, written after the first `error: …` line as a notice (exit 2). In
JSON mode a usage error is one `{"error","code":"usage_error"}` object like
every other error. Command errors include the resolved record ID or path when
those details explain the failure, as STD-02@11 §R26 requires.

### Consequences

- Wrappers still branch on exit code 2 and the stable `code`.
- Cost: a script reading human-mode stderr gets several lines for a usage
  error and one line for a command failure.

## cw_base::Error holds a boxed cause and carries no non_exhaustive

**Recorded:** 2026-11-24
**Code anchors:** the kit's `cw_base::Error`, `cw_base::Kind`; `crates/constellation-store/src/error.rs` (`impl From<Error> for cw_base::Error`); `crates/constellation/src/error.rs`

### Context

STD-02@11 §R10 says library code never returns `Box<dyn Error>` and that a
failure is classified from structure, never from a message. §R11 asks the
surface error type to be `#[non_exhaustive]` when it is part of a public API.
The store and the core both return the kit's `cw_base::Error`, which wraps a
unit's typed error in a boxed cause beside a `Kind` and a stable code, and
`Kind` is a plain enum.

### Decision

Three readings of the standard are deliberate. §R10: `cw_base::Error` holds
the box inside a typed struct built only through `Error::new` from the unit's
one translator, each unit keeps its typed `thiserror` enum intact behind it,
and a caller classifies by `Kind` and code or by `downcast_ref` to the typed
enum, never by message. §R11: `Error` has private fields and one constructor,
so it cannot be built or matched field by field from outside; `Kind` is not
`#[non_exhaustive]`, so that adding a kind breaks every match that must decide
about it, and the binary maps `Kind` to an exit code in one exhaustive match.
§R12: each unit translates with one `From` impl beside its enum.

### Consequences

- A new unit writes one translator, and a surface handles one type whatever
  the unit.
- Cost: a surface reaches a variant only by `downcast_ref`, and a new `Kind`
  is a breaking change for every surface that matches on it.

## Owner-only checks are no-ops without Unix modes

**Recorded:** 2026-09
**Code anchors:** the kit's `cw_fs::create_private_dir`, `cw_fs::inspect_dir`, `cw_fs::inspect_file`; `crates/constellation-store/src/store.rs::Store::write`, `Store::read`

### Context

STD-05@1 §R8 wants state created owner-only regardless of the umask, and §R9
wants it refused when it is foreign-owned, writable by others, or reached
through a link. std has no safe way to get the effective uid, and Windows has
no mode bits; STD-05 says a platform without file modes meets both rules with
owner-only ACLs.

### Decision

Deviation from STD-05@1 §R8 and §R9 for platforms without Unix modes: the
data directory is created `0700` and the files `0600`, and every load refuses
foreign ownership, a group or other permission bit and a link, on Unix. On
other platforms the kit's `cw-fs` creates and checks nothing: its owner and
mode check returns success and its files are opened with the default access
list. Setting and checking owner-only ACLs would need a Windows security API
the kit does not take.

### Consequences

- Unix, where CI runs the template, meets both rules in full.
- Cost: on Windows a store is as private as its parent directory's access
  list makes it, and nothing refuses a store another user can read.

## Design docs cite public references, not private tracker IDs

**Recorded:** 2026-12
**Code anchors:** `scripts/check-private-task-ids.sh`; `docs/design/CONVENTIONS.md`; `docs/design/_templates/`
**Principles:** CP-1 over convenience, because a private tracker ID in a
published design doc is a leak; CP-8, because the exception has had to be
restored after being removed, so the correction belongs in a recorded rule.

### Context

STD-06@7 §R13 asks docs to cite task ids as plain text with a verb phrase,
in a Task References list ending each numbered doc.
`scripts/check-private-task-ids.sh` rejects every private tracker ID in the
`ORB-<number>` form in a tracked file outside `docs/standards/`; it runs in
`make structure`, `make ci-fast` and CI. Guidance that tells authors to cite
task IDs therefore produces a design doc that fails CI as soon as a template
placeholder is filled with a real ID, exactly as the templates used to
instruct. A later documentation validation run already re-applied §R13
literally and removed this exception once; without a recorded deviation,
nothing tells the next run that the private-ID gate wins here.

### Decision

Deviation from STD-06@7 §R13 for task-ID citation only: design docs cite
completed work with a public issue or pull request reference (for example,
`#123`), followed by a verb phrase describing the work, and must not include
private tracker IDs. The rest of §R13 stands: live progress is read from the
tracker and never copied into design docs. While a public reference is
unavailable, the template placeholder stays in a draft and is replaced
before the doc is accepted. `canon.toml` lists this deviation under
`[[adopt.deviation]]`, citing STD-06@7 §R13, so a documentation validation
run does not re-apply the plain-text task-ID rule here.

### Consequences

- A template filled as instructed passes `scripts/check-private-task-ids.sh`,
  and the gate itself is unchanged: it still rejects private tracker IDs.
- Cost: a citation in a published design doc cannot be traced to the
  private tracker from the doc alone; provenance lives in the tracker and in
  the public issue or pull request it cites.

## Units keep free functions and forwarded names until they are restructured

**Recorded:** 2026-12
**Code anchors:** `crates/constellation-core/src/app/`, `crates/constellation-store/src/`
**Principles:** CP-4 over CP-6 because moving the existing operations to
their owning types can wait until the unit is restructured. CP-5 limits
the findings to what the review checked.

### Context

Constellation adopted STD-02 before version 19. The adoption rule in
STD-02@21 allows existing units to record their departures from the Rust
rules until they are restructured. The owner accepted the assessment of
25 December, including the additional forwarding in the two rule modules.

### Decision

Keep existing units in place. Apply the rules to each unit when it is
restructured.

- **R59, deviation.** Other units call free functions for operations that
  belong on an owning type. In `app/tool` these include `status`, `status_in`,
  `orbit_root`, `scoped_root`, `orbit_status_in`, `inspect` and `orbit_env`.
  The same pattern occurs in hub, catalog, home, plugin, template and the
  store crate. The December review counted about 320 free functions visible
  beyond their module. Some are pure decisions, which the rule allows.
  The review did not classify them individually.
- **R58, deviation.** Parents forward functions of their children.
  `catalog/mod.rs` forwards `fetch` as `fetch_source` and forwards
  `staging_dir`. `template/mod.rs` forwards `resolve`, `is_commit`,
  `normalize` and `subdir_ok`. `hub/mod.rs` forwards functions through
  `engine`, and both `home/mod.rs` and `hub/mod.rs` forward `inspect`.
  `catalog/rule/mod.rs` forwards functions from `entry` and `location`,
  which itself forwards four from `crate::remote`. `plugin/rule/mod.rs`
  forwards functions from `compat`, `manifest` and `permission`.
- **R60, no deviation.** The units under `app/` are application units.
  The rule exempts them, so they may receive the whole `Host`.
- **R61, nothing to declare.** No unit is split into subdomains. Hub and
  Template keep rules in sibling `rule.rs` leaf modules; Tool, Catalog and
  Plugin use `rule/` module directories; Home, Node and Status have no rule
  module.
  The existing gate refuses import cycles between units.

### Consequences

- Retire each deviation when the last affected unit conforms.
- Cost: a caller can reach these functions without going through a type
  that owns the subject, and only review catches a new one.

## Standard rules this template does not exercise

**Recorded:** 2026-09

### Context

The [adopted standards](../../standards/README.md) are pinned to the canon.
Some of their rules govern things this template's code does not do. A project
grown from the template must not read their absence as a waiver.

### Decision

These rules are met trivially today because the code does not do what they
govern. Each binds as soon as it does, and this entry is edited then:

- No destructive verb, prompt, removed flag or default filter: STD-01@4 §R5,
  §R27, §R35 (and §R33's default-filter clause).
- No agent or script hand-off, no recovery path: STD-02@11 §R25, §R33.
- No async code, channels or nested locks in the product: STD-03@2 §R1–§R3.
  Tests use bounded channels and deadlines for thread and child waits (§R2,
  §R17, §R22). One store file, so no multi-store commit or replay: §R8, §R9.
- No spawned or detached processes in the product: STD-03@2 §R11–§R16 and
  STD-05@1 §R10–§R12. Test fixtures that spawn the binary follow STD-03@2
  §R17–§R20.
- No installed defaults, long-lived processes, moving references,
  integrity guards, deletion, remote calls or git automation: STD-03@2
  §R25–§R32.
- No capability-dependent tests: every test runs on every CI runner, so
  there is nothing to skip (STD-04@2 §R8).
- No authorization, plugins, credentials, listeners, consent or tokens:
  STD-05@1 §R3, §R4, §R15–§R19, §R21, §R22, §R25. The binary makes no
  network request at all (§R20). Its one identity is the audit line's
  `actor`, which the kit reads from `USER`, else `USERNAME`: a claim, not an
  identity the OS vouches for. §R1 and §R2 apply to it as a claim: it is
  stored in its own field and never used as authority.
- No persisted free text except content the caller asked to store, kept
  verbatim, so there is no redaction layer (STD-05@1 §R13, §R14). The audit
  log persists identifiers and stable codes only; the integration tests pin
  its fields, and adding a free-text field to it brings §R13 into force.

### Consequences

- A reviewer checks a new feature against this list first.
- Cost: the list goes stale unless the change that starts doing one of
  these things also edits it.
