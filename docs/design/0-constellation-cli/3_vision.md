---
title: Constellation CLI — Vision
owner: claude
created_date: 2026-12-28
updated_date: 2026-12-28
status: Accepted
feature: constellation-cli
doc_role: vision
type: design
summary: How a person could set up agents by asking, carry a Hub to another machine and choose which shared tools to trust.
---

# Constellation CLI — Vision

A direction, not a commitment. Feature designs may change shape, and they should keep moving this way. Nothing here is approved to build. What is built today is in the design.

## 1. The outcome

**From a bare machine to working agents, by asking.** A person tells their agent what they want to work on. The agent asks the few questions only that person can answer, and Constellation does the rest: the tools, the repositories and the links between them. Nobody has to learn four programs to start using them together. At any moment one command says what is there, what is missing and what comes next, and the answer comes from looking at the machine, never from remembering.

**The setup belongs to the work, not to the machine.** A Hub describes the repositories it coordinates, the tools it uses and the templates it trusts, and that description travels with it. Taken to its end, a new machine needs only the Hub: from it, Constellation brings back the same working place. A machine can be lost, replaced or added without losing how the work was arranged.

**People build on each other's work without giving up control.** Good ways of working spread as templates and plugins that anyone can publish and anyone can find. Whatever arrives can be read first, is exactly what was read, and does nothing until its owner allows it. Growing the ecosystem never means trusting more than you chose to.

The end of it is that setting up stops being work. Orbit, Canon, Scribe and Formation stay separate tools, each good at its own job, and Constellation makes them feel like one place.

## 2. Open questions

1. What should a new machine get back besides the repositories: Orbit's tasks and Scribe's records too? If so, does Constellation move them, or does each tool?
2. Should a Hub fix the versions of its tools, so that every machine runs the same ones?
3. How much may an agent do on its own from the "next" list, and which steps always wait for the person?
4. When does one packaged download replace installing each tool separately?
5. What makes a catalog trustworthy once there are many: signatures, reviews or the publisher's name?
6. How does a person find a plugin in a catalog they have not added yet, without that search becoming a recommendation?

## 3. References

- [The implemented design](2_design.md)
- [Project overview](1_overview.md)

## Task References

- [#245](https://github.com/constellation-works/constellation-cli/pull/245) adopted the standard for project visions.
