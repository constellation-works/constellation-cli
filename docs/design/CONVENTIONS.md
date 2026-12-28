---
title: Design Doc Conventions
owner: claude
status: Accepted
type: design
summary: How a feature's design docs under docs/design/ are laid out, what their frontmatter carries, and what earns a decision entry.
created_date: 2026-09-26
updated_date: 2026-12-28
---

# Design Doc Conventions

How design docs under `docs/design/<feature>/` are laid out, condensed from
the design-doc conventions of Orbit, the constellation project this
template follows, and from STD-06.

## 1. Folder layout

Every designed feature keeps its own folder and scaffolds `1_overview.md`,
`2_design.md` and `4_decisions.md` from the start; `3_vision.md` is optional
(STD-06 R2). Those four are the only permitted top-level files: a mechanism
contract goes under `specs/` and lookup material under `references/`. A new
`4_decisions.md` may stay empty until a decision meets the criteria below.

```
docs/design/<feature>/
├── 1_overview.md     what and why
├── 2_design.md       how it works today; ends with Concerns & Honest Limitations
├── 3_vision.md       open questions and directions, labelled as speculation
├── 4_decisions.md    titled decisions with Context · Decision · Consequences (Cost:)
├── specs/            one prescriptive mechanism contract per file
└── references/       glossary and other lookup docs
```

Start a feature by copying the scaffold:

```sh
mkdir -p docs/design/<feature>
cp docs/design/_templates/{1_overview,2_design,3_vision,4_decisions}.md docs/design/<feature>/
cp -r docs/design/_templates/{specs,references} docs/design/<feature>/
mv docs/design/<feature>/specs/_mechanism.md docs/design/<feature>/specs/<mechanism>.md
```

Folder names are lowercase, hyphenated and singular. No `README.md`,
roadmap, changelog or tutorial inside a feature folder.

## 2. Frontmatter and sections

Every numbered doc keeps the frontmatter from `_templates/` (`title` equals
the H1, `status` is `Draft` until reviewed, then `Accepted`; `doc_role`
matches the filename; `created_date` stays as first written;
`updated_date` records the date of the latest content edit and stays the
same for further edits on that date; both dates use `YYYY-MM-DD`; STD-06 R4,
STD-09 R29). The entry document also carries the delivery `stage` and `next`
step. Give each design a permanent `id: DS-nn` in its overview
(STD-06 R18). Assign the next unused number in creation order starting at
`DS-01`. Keep it out of the folder name and never reuse or change it.
The project design has `DS-00` and lives in `0-constellation-cli/` with
a required `3_vision.md`. The board reads the project name from
`[workspace] name` in `constellation.toml`. Run `make feature-board` after
changing the entry fields.
Each numbered document ends with a **Task References** list. Cite completed
work with a public issue or pull request reference (for example, `#123`),
followed by a verb phrase describing the work. Private tracker IDs, including
IDs in the `ORB-<number>` form, are internal and must not appear in published
design docs. While a public reference is unavailable, keep the template
placeholder in a draft and replace it before accepting the doc. Keep live
progress in the tracker rather than copying counts into design docs. This
departs from the plain-text task-ID citation in STD-06@7 §R13; the deviation
is recorded in [Kit — Decisions](kit/4_decisions.md#design-docs-cite-public-references-not-private-tracker-ids).

## 3. What earns a decision entry

A decision enters `4_decisions.md` through one of two doors:

1. **It explains surprising code** — name the file and symbol in
   `**Code anchors:**`.
2. **It governs future decisions** — a standing rule a reader can apply to a
   case nobody has seen yet.

Either way it names a real alternative and a non-trivial `Cost:`. Everything
else is design prose in `2_design.md`. A departure from an adopted
constellation standard is always a decision entry, citing `STD-nn@<version> §Rn`.
Each entry also carries a `**Principles:**` line naming the canon principles
that decided it and any trade-off (`CP-a over CP-b`) with a reason.

A superseded entry stays in place (STD-06 R11). Its first line under the title
is the bold label `**Superseded by:**` followed by a link to the successor's
title, spelled exactly so:

```markdown
**Superseded by:** [successor title](#successor-anchor)
```

A sentence on what replaced it follows. The entry's code anchors name what
replaced the deleted code, and a dated `Update` line records a mechanism that
moved while the decision stands.

## 4. Links and ids

Link to repository files with relative paths. In published design docs, cite
work with public issue or pull request references and a phrase describing the
change; do not include private tracker IDs. Keep live task progress in the
tracker (STD-06 R13). Use placeholders in examples and help text.
