---
title: <Feature> — Decisions
owner: "<agent family: codex | claude | grok | gemini>"
created_date: YYYY-MM-DD
updated_date: YYYY-MM-DD
last_validated: YYYY-MM-DD
status: Draft
feature: <feature-slug>
doc_role: decisions
type: design
summary: <one-line hook for agent retrieval — non-empty, single line>
tags: [<feature-slug>]
paths: ["crates/<crate>/**"]
related_features: [<feature-slug>]
related_artifacts: []
---

# <Feature> — Decisions

Record non-obvious decisions here by title. Public references carry provenance; superseded decisions remain in place so their original reasoning stays legible. A superseded decision opens with the bold label `**Superseded by:**` and a link to its successor. See [CONVENTIONS.md §3](../CONVENTIONS.md#3-what-earns-a-decision-entry) for the admission rule and required `Cost:` line.

<!-- Copy ONE of the two blocks below for each new decision. Delete this comment in real docs. -->

## <short title, noun phrase>

**Recorded:** YYYY-MM · <public issue or PR reference> — <verb phrase describing the work>
**Code anchors:** `crates/<crate>/src/<file>.rs::<symbol>`
**Principles:** <CP-n or CP-a over CP-b, with the reason>

### Context

<What forced a decision. The constraint, not the narrative.>

### Decision

<What was chosen, stated so a reader can act on it.>

### Consequences

- <What is now true.>
- Cost: <what this gives up — something a reader could not infer from the decision itself.>

## <short title, noun phrase>

**Recorded:** YYYY-MM · <public issue or PR reference> — <verb phrase describing the work>
**Principles:** <CP-n or CP-a over CP-b, with the reason>

### Context

<The recurring tradeoff this settles.>

### Decision

<The standing rule, phrased so it applies to a case nobody has seen yet.>

### Consequences

- <What this rules out.>
- Cost: <what the rule costs when it binds.>

## Task References

- <public issue or PR reference> — <verb phrase describing the work>

> Use a public issue or pull request reference followed by a verb phrase.
> Private tracker IDs are internal; replace placeholders before publication.
