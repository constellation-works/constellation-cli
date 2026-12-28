---
title: "Constellation CLI design choices"
owner: claude
created_date: 2026-12-13
updated_date: 2026-12-28
status: Accepted
feature: constellation-cli
type: design
doc_role: decisions
summary: "Standing choices for the Constellation CLI: identity, the two stores, computed status, digest checks, tool ownership and plugin trust."
---

# Constellation CLI design choices

The operator accepted the implemented defaults for the four CLI stages on 2026-12-13. The [overview](1_overview.md#accepted-defaults) compares them with the alternatives.

Each is written to decide cases nobody has seen yet.

## Constellation owns workspace identity

A workspace's id is made by Constellation, once, and written into the workspace's own `constellation.toml`. No other system's id is ever used as a key, in a manifest or in the registry. Another system's id for the same workspace is recorded beside it as a binding and can be lost and found again without touching the identity. The alternative is to reuse Orbit's workspace id, which the first draft did. That makes one id fewer, and makes it impossible to name a workspace before Orbit is installed or after Orbit forgets it.

**Principles:** CP-1 over CP-4: an identity that another tool can change or withhold is not a record Constellation can keep. CP-2: an id is the costliest thing to change after workspaces carry it.

Cost: Every workspace has two ids where Orbit is bound, and one more file at the root of every node. `status` has to check that the two still point at the same directory.

## The portable file decides, and the registry is an index

Anything a team or a second machine needs is written in a file that travels with the repository. The SQLite registry records only where things are on this machine, and every row in it can be rebuilt from those files, the tool receipts and the template snapshots. Where the two disagree, the file wins. The alternative is the registry as the one authority with an export. That is one store fewer, and it leaves a second machine or a deleted database with nothing.

**Principles:** CP-1: a record that exists only in one machine's database is one disk away from lost. CP-3: one rule settles every disagreement between the two stores.

Cost: Every mutating command writes two places in a fixed order, and a field added to the registry needs a home in a file first.

## Status is computed, and every command converges

No command stores how far a setup has got. `status` inspects what exists, and each step of a mutating command checks before it acts, so running a command again finishes it. The alternative is a saved wizard position or an operation journal. That can replay a step exactly, and it can also disagree with the disk after a crash or a hand edit.

**Principles:** CP-5: what is true is read from the system, not from what an earlier run expected. CP-3: recovery is the same command as the first attempt.

Cost: Every step needs a check that is as careful as the action, and `status` does more work on each run.

## Whatever is fetched is checked against a digest and then kept unchanged

A tool binary, a template and a plugin are each verified against a digest before first use, stored where nothing edits them, and checked again when used. A newer copy is taken only by an explicit act. The alternative is to fetch the latest at each use. That is always current, fails offline, and makes two runs of one command differ.

**Principles:** CP-1 over CP-4: refusing an unverified copy costs a step and prevents installing something other than what was inspected. CP-5: a digest is evidence, a moving reference is an expectation.

Cost: Updates are a deliberate act for every kind of content, and snapshots and previous tool versions take disk space.

## Each tool signs its own releases

Orbit, Canon, Scribe and Formation each sign their release checksum list with a separate key. The CLI checks the signature against the requested tool's compiled-in keys and checks the platform asset against that list before it runs anything from the release. Orbit publishes an archive. The other three publish standalone executables. Both formats use the same version check, receipt and link switch. The alternative is a single shared key, compiled into the CLI and trusted for every tool. That is one key to hold and rotate, and it proves only that a trusted publisher signed the list, not that the tool's own publisher did, so one compromised key could authenticate any tool's release.

**Principles:** CP-1 and CP-5 over CP-4 because each publisher must authenticate its own release even when that requires maintaining separate keys. CP-3 keeps verification and activation the same for both formats.

Cost: Each publisher must sign each release. A new signing key requires a CLI update before users can install releases signed with that key.

## The CLI owns only what it can prove it installed

A receipt beside the binary identifies that binary by digest. Pruning a superseded version requires evidence for the whole directory. Each new receipt records every payload file and a tree digest. A binary-only receipt remains readable for rollback. It cannot establish who wrote other files in the directory, so the installer retains that version during pruning.

Publish the receipt and payload together after checking the version in a private attempt directory. An interruption before publication can leave staging data that a later invocation cannot attribute safely. Each retry uses a fresh directory and reports leftovers. The cost is disk space until the user inspects and clears them.

The CLI upgrades and removes only what it owns. A tool installed any other way, npm included, is reported and left exactly as it is, and still satisfies every prerequisite. The alternative is to adopt or replace existing installs so that every machine looks the same. That is tidier, and it means a setup tool modifying software it did not put there.

**Principles:** CP-1: never alter what belongs to another owner. CP-7: one job, installing its own copies, and nothing at the edges.

Cost: Two installs of one tool can coexist, so `status` must say which one runs. A user who wants the managed copy removes the other one themselves.

## Discovery runs nothing, and install is not enablement

Searching and inspecting a plugin read data files only. Installing places verified bytes with the target tool and stops. Whether the plugin may run, and what it may touch, is decided in that tool by its own consent step, which the CLI never performs. The alternative is one command that installs and enables with the requested permissions. That is one step for the user, and it turns reading a catalog entry into consent.

**Principles:** CP-1 over CP-4: three explicit acts cost two more commands than one. CP-9: each consent stays with the owner of what it governs.

Cost: A new plugin takes a catalog, an install and an enable before it does anything, and the CLI cannot show a plugin working.

## The CLI never asks a question

Every answer a command needs is a flag, and a command with an answer missing fails and names the flag. An agent or a person supplies it. The alternative is an interactive wizard. That is kinder to a person with no agent, and it is a second path through every command that agents and scripts cannot use and tests must cover twice.

**Principles:** CP-3: one path for people, agents and scripts. CP-4: no second surface to build, document and keep in step.

Cost: A person alone at a terminal types more, and relies on error messages to learn what is needed.

## A third-party name never stands alone

Anything published by someone other than Constellation is always named with where it came from, as `<catalog>/<name>`. A bare name can only mean the built-in or official one, and reserved prefixes keep a third party from taking a name that looks official. The alternative is Homebrew's rule, where a bare name falls through to added sources. That is shorter to type, and it lets a same-named entry be installed by accident.

**Principles:** CP-1 over CP-4: the longer name is the provenance. CP-3: the same rule for plugins, catalogs and templates.

Cost: Third-party names are longer, and an author cannot make their plugin the default for a bare name.
