---
title: Kit — Design
owner: claude
created_date: 2026-11-27
updated_date: 2026-11-28
last_validated: 2026-11-28
status: Accepted
feature: kit
doc_role: design
type: design
summary: How the kit's decisions reach every kind of copy and which check holds each decision to the kinds that carry it.
tags: [kit, decisions]
paths: ["scripts/**", "docs/design/kit/**"]
related_features: [kit]
---

# Kit — Design

The current implementation: what the kit's folder holds, which regions of its
decisions drop with a kind, and the gate that checks them. The reasons for each
deviation are in [4_decisions.md](./4_decisions.md); the problem the folder
solves is in [1_overview.md](./1_overview.md).

## 1. What reaches each kind

Every kind of copy holds, in [4_decisions.md](./4_decisions.md), an active
decision for each standard deviation that its own code and scripts carry, and
for each rule they leave unexercised. Nothing in the folder names the example,
so it survives in every kind.

- A decision about a gate script, a Makefile target or a vendored file sits
  outside any region and reaches every kind.
- A decision about the crates sits inside a crates region of the file, so the
  `workspace` kind, which has no crate, drops it.
- `scripts/template-manifest.txt` lists the file as `regions`.
- A deviation the example alone carries stays in the example's own decisions.

## 2. Verification

`scripts/check-template.py` names each decision by title and the kinds that
carry it, and fails when a title is missing, superseded, or sits on the wrong
side of a `crates` region. `crates/constellation/tests/template.rs` runs the same
check on the copy `scripts/init.sh` makes for each kind, and the template's CI
runs it on each kind's scratch copy.

## 3. Concerns & Honest Limitations

- The check holds a decision to the kinds that carry it by title; it does not
  check that a decision's reasoning is still true. A title that stays while the
  code changes is caught only in review.
- A new gate script or Makefile target that deviates from a standard needs a
  new entry and a new title in `scripts/check-template.py`; nothing detects the
  missing entry from the script alone.
