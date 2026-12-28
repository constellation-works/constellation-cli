---
title: Kit — Overview
id: DS-01
owner: claude
created_date: 2026-11-27
updated_date: 2026-12-28
last_validated: 2026-11-28
status: Accepted
feature: kit
doc_role: overview
type: design
summary: The decisions every kind of copy keeps, a record of each standard deviation and each rule left unexercised by the code and gate scripts that copy still carries.
stage: shipped
next: —
tags: [kit, decisions]
paths: ["scripts/**", "docs/design/kit/**"]
related_features: [kit]
---

# Kit — Overview

The kit's folder keeps the decisions that every kind of copy of this template
carries. `scripts/init.sh` removes the design folder of the example with the
example, so a deviation recorded only there would leave every other kind of
copy; the kit's folder is the part of the design record that survives in each
kind.

## 1. Motivation

A deviation recorded only in the example's decisions left every other kind of
copy, because the code and the gate scripts that deviate stay: a project made
with `cli-bare` or `workspace` carried the deviation and no record of it, and a
reviewer reading its decisions could not tell a deliberate departure from a
mistake.

## 2. Core Concepts

- **Kit decision** — an active entry in [4_decisions.md](./4_decisions.md) for a
  standard deviation, or a rule left unexercised, that the code and scripts of
  every kind of copy carry.
- **Crates region** — the part of the decisions file that only kinds with
  crates keep; the `workspace` kind drops it.
- **Example's decisions** — the deviations only the example carries, kept in
  the example's own decisions (`docs/design/constellation/4_decisions.md`).

## 3. At a Glance

| Concern | File |
|---------|------|
| The decisions every kind keeps | [4_decisions.md](./4_decisions.md) |
| How the folder survives each kind | [2_design.md](./2_design.md) |
| The gate that holds each title to its kinds | `scripts/check-template.py` |
| Which kinds ship the file, and its regions | `scripts/template-manifest.txt` |
