---
title: <Feature> — Design
owner: "<agent family: codex | claude | grok | gemini>"
created_date: YYYY-MM-DD
updated_date: YYYY-MM-DD
last_validated: YYYY-MM-DD
status: Draft
feature: <feature-slug>
doc_role: design
type: design
summary: <one-line hook for agent retrieval — non-empty, single line>
tags: [<feature-slug>]
paths: ["crates/<crate>/**"]
related_features: [<feature-slug>]
related_artifacts: []
---

# <Feature> — Design

<!-- Scope paragraph: what this doc covers (the current implementation) and what
     it deliberately leaves to 3_vision.md or another feature. -->

## 1. <Mechanism>

<!-- Describe one mechanism: how it works today, the key types/files, the
     invariants it holds. Add as many numbered mechanism sections as needed. -->

## N. Concerns & Honest Limitations

<!-- MANDATORY final section. Name the known sharp edges, failure modes, and
     things deliberately left unsolved. A design doc with no limitations section
     reads as either incomplete or dishonest — do not omit it. -->

## Task References

- <public issue or PR reference> — <verb phrase describing the work>

> Use a public issue or pull request reference followed by a verb phrase.
> Private tracker IDs are internal; replace placeholders before publication.
