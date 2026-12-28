---
title: "The Constellation CLI"
id: DS-00
owner: claude
created_date: 2026-12-13
updated_date: 2026-12-28
status: Accepted
feature: constellation-cli
type: design
doc_role: overview
stage: shipped
next: "—"
summary: "One Rust command that sets up a machine, its Hubs and nodes, manages signed Orbit releases, and finds third-party plugins, built so an agent can guide the whole setup."
---

# The Constellation CLI

`constellation` is one command that takes a bare machine to a working Hub. It creates the home directory, installs Orbit, detects externally installed Canon, Scribe and Formation, scaffolds or adopts Hubs and nodes from a built-in or registered template, and lets a user find and inspect plugins written by other people. It is built from the Rust CLI template and may later be the base of a packaged distribution.

The operator accepted the implemented defaults for S1 through S4 on 2026-12-13. All four stages shipped on the integration branch. Release signing and official catalog publication remain separate. The CLI can manage signed Orbit releases and detect external Scribe, Canon and Formation installations. Each additional managed tool needs its own verified release. A user can test a private catalog locally while publication of the official catalog remains separate.

The [vision](3_vision.md) describes where the project could go next.

## The first ten minutes

Ada installs the program and tells her agent to set up Constellation. The agent loads the guide skill the program installed, and from then on asks the program what to do next. Output is illustrative. Ada completes Orbit’s first-run command and installs Scribe externally before creating the Hub.

```text
$ constellation init
created   /Users/ada/.constellation
linked    constellation-guide into ~/.claude/skills
NEXT    add ~/.constellation/bin to PATH

$ constellation status
HOME    ready
TOOL    orbit      absent
NEXT    constellation tool install orbit      a Hub needs Orbit to operate

$ constellation tool install orbit
verified   orbit 0.60.0   signature and checksum
installed  ~/.constellation/tools/orbit/0.60.0
NEXT    orbit init --non-interactive --machine-name <name> --task-prefix <ABC>

$ constellation hub init workshop --tool scribe --division studio
created     /Users/ada/workshop   from constellation-hub, nothing committed
identified  workshop  cws_01JF4T7Q2M8XK3V9B6N5RDWHPA
bound       orbit workspace ws_workshop
recorded    hub workshop in division studio
NEXT    scribe init --provider claude-code --target /Users/ada/workshop

$ constellation node init toolkit --hub workshop
$ constellation node init lantern --hub workshop --dependency toolkit
identified  lantern  cws_01JF4TB81R6PG9S2V5A7MJQYTC
recorded    node lantern in workshop, needs toolkit
```

The agent asks Ada the questions only she can answer: what the Hub is for, which tools she wants, a machine name, a task prefix. Every answer becomes a flag. If the session ends half-way, the next one runs `constellation status` and carries on from whatever is true.

## What shapes the design

- **Constellation owns workspace identity.** Every Hub and node gets one id, written into the workspace's own `constellation.toml` so it travels with the repository. It survives a rename, a move, a change of Hub, a second machine and a lost registry. Orbit's id is mapped beside it and never relied on.
- **A workspace is identified first and operational second.** Orbit is needed for a Hub to run anything, and has no part in giving it an id.
- **Setup state is computed.** `status` inspects the machine and lists what is missing. Nothing remembers a wizard position, so nothing can be stuck in one.
- **Every command converges.** A second run finishes what the first left and changes nothing else. A failed `hub init` is resumed by running it again.
- **The CLI never asks a question.** The agent asks the human. People, agents and scripts share one code path.
- **The manifest is portable and the registry is rebuildable.** A Hub's `constellation.toml` says which nodes it has. The SQLite registry says where they are on this machine and can be rebuilt from the manifests, the tool receipts and the template snapshots.
- **Whatever comes from elsewhere is checked against a digest and then kept unchanged.** That holds for a tool's binary, a template and a plugin.
- **The CLI coordinates, and each tool keeps its own files.** It runs one tool command in a workspace, Orbit's own `workspace init`. Everything that edits provider settings or fixes a permanent choice is printed as the next step.

## Identity in one table

| Event | The id |
|---|---|
| Cloned onto another machine | Read from the clone's `constellation.toml` |
| Registry deleted | Read back from the manifests by `hub register` |
| Checkout moved, or workspace renamed | Unchanged |
| Node moved to another Hub, or a Hub made a node of a parent | Unchanged |
| Directory copied | Refused as a duplicate, or given its own id with `--new-id` |
| Orbit renamed, removed or absent | Unchanged. Only the separate binding is affected |

[Identity](2_design.md#identity) has every case, including two machines that each made an id.

## Tools as verified binaries

`tool install` downloads a signed release, verifies the signature and checksum before the binary is ever run, and places it under `~/.constellation/tools/` with a receipt. Upgrades switch one link only after the new version has verified and started, and keep the previous version for rollback. The CLI owns only what is under that directory with a matching receipt.

A tool that is already installed some other way, including with npm, is shown as external and left alone. It satisfies every prerequisite as it is. The first draft's npm-only install is withdrawn.

## Templates from the first release

`hub init` and `node init` copy a template. With no flag they use the two built into the program. A user registers their own from any directory or Git repository and names it.

```text
$ constellation template register rust-cli git+https://github.com/constellation-works/rust-cli-template#agent-main --kind node
resolved    agent-main to 2b51a84dd46992aa072bab79bdcb19720c7e7bae
registered  rust-cli (node)  sha256:6c1f04d2…e2a9

$ constellation template list
TEMPLATE            KIND  ORIGIN      SOURCE                                                      DIGEST
constellation-hub   hub   built-in    this program                                                1d7c0b6a
constellation-node  node  built-in    this program                                                9a4e21f7
rust-cli            node  registered  git+https://github.com/…/rust-cli-template @ 2b51a84dd469   6c1f04d2

$ constellation node init lantern --hub workshop --template rust-cli
```

A registered template is an unchanging snapshot: a Git source is pinned to a commit, the tree has a content digest, the stored copy is read-only and checked again at each use, and `init` works offline. The source is read again only on an explicit `--refresh`. A template is files and runs nothing. `template show` marks the files that can act later: executables, CI workflows and agent instruction files. Names starting with `constellation-` are reserved. A team shares templates by listing them, digest included, in the Hub's manifest. [Templates](2_design.md#templates) has the conflict rules.

## Finding plugins from other people

The model is Homebrew's taps. A **catalog** is a Git repository of plugin descriptions, and anyone can publish one. The official catalog is built in. A user adds another with `constellation catalog add`, which is the first of three separate acts of trust.

```text
$ constellation plugin search notes
PLUGIN                  ORIGIN       TOOL   VERSION  COMPATIBLE  SUMMARY
official/release-notes  official     orbit  2.0.1    yes         Release notes from shipped tasks
acme/release-notes      third-party  orbit  1.2.0    yes         Draft release notes from merged tasks
```

A bare name resolves only in the official catalog, so a third-party plugin can never be installed by mistaking it for an official one. Searching and inspecting fetch data with Git and run nothing. `plugin show` reports the source commit, its digest, the target tool, compatibility and the permissions the plugin requests.

Installing takes the digest the user inspected and `--confirm`. The CLI fetches the source, checks it against that digest, and only then hands the verified bytes to the tool. The plugin arrives installed and inert. Enabling it and granting what it may touch is a separate step in the tool that runs it, which for Orbit is `orbit plugin enable --grant`.

[Plugins and catalogs](2_design.md#plugins-and-catalogs) has the catalog format, how an author gets listed and what waits.

## What ships first

| Stage | You can | Ready when |
|---|---|---|
| S1 | Create the home, see status, install and upgrade verified tools, load the guide | An agent reaches verified tools from a clean machine using only the skill and `status`, and an npm-installed tool is left alone |
| S2 | Create or adopt a Hub with its own id, register and use templates, group Hubs in a division | The fresh, existing-workspace and second-machine walkthroughs pass and an injected failure resumes |
| S3 | Create or adopt nodes, record dependencies, nest a Hub under a parent | The two-Hub walkthrough passes and cycles are refused |
| S4 | Add catalogs, search, inspect and install an Orbit plugin | A third-party plugin is found, verified by digest and installed with no code run and nothing enabled |

Waiting: templates found by catalog search, cloning a Hub's nodes onto a new machine, a packaged distribution, signed catalogs and search across catalogs the user has not added. [What waits](2_design.md#what-waits) gives the reason for each.

## Direction already given

These came with the selection of this entry and are built into the design. They are recorded here, and not as open choices.

- Constellation owns workspace identity, independent of Orbit, with Orbit's id mapped separately.
- Status and next steps are computed.
- Hub manifests are portable and the local registry is rebuildable.
- Local and Git templates are in the first release, as unchanging snapshots.
- Plugin catalogs are Git repositories, and a plugin is verified against a digest before install.
- Tools are verified managed binaries, and external installs are respected.

## Accepted defaults

These defaults apply to the four delivered stages. The last column records the alternatives considered.

| Choice | Accepted default | Alternative |
|---|---|---|
| How the program is invoked | One program, `constellation`, with `hub`, `node`, `template`, `tool`, `catalog` and `plugin` as nouns | A second `hub` command is shorter. It gives every Hub command two spellings and collides with GitHub's older `hub` program wherever that is installed |
| The verb for a newer tool version | `tool upgrade`, keeping `update` for editing a record's fields | `tool update --all`, as outlined and as the tools' own `orbit update` says. One verb would then mean two things, against the CLI standard |
| Missing Orbit | Refuse by default and print the install command. `--without-orbit` creates an identified Hub and binds Orbit later | Warning and carrying on by default saves a flag. A first-time user would then have a Hub that cannot run anything and may not notice |
| What counts as a verified tool | A signature on the release's checksum list, checked with a key compiled into the CLI. Scribe, Canon and Formation would each need to start signing | Accepting a checksum alone lets all four be managed at once. A checksum fetched beside its file shows the download was not damaged, not who made it |
| A file in every node | `constellation.toml` at each node's root, committed, carrying its id | Keeping ids only in the Hub's manifest writes nothing into a node. A node would then lose its identity when it leaves the Hub or is registered elsewhere |
| What a division is | A name shared by Hubs, for filtering and for naming the chief that commands them | Making it a parent Hub removes a concept. Every grouping would then need its own repository and records |
| How far `tool install` goes | It installs the program and hands over the tool's first-run command | Running first-run too saves two steps. It would fix Orbit's permanent task prefix and edit provider settings without the user choosing |
| Whether the CLI prompts | Never. Every answer is a flag | A prompt helps a person with no agent. It adds a second code path that agents cannot use |
| Whether a template may run a setup script | Never. Its commands are printed as next steps | Running a declared script finishes setup in one command, as the Rust CLI template's own script expects. It would run third-party code during `init` |
| How a third-party name resolves | Only with its catalog, `acme/release-notes` | Homebrew lets a bare name fall through to added taps. A same-named plugin could then be installed by accident |

[Operating boundaries](2_design.md#operating-boundaries) covers release trust, ownership and portable identity.

## Scope

This design covers the CLI only. It leaves the status of the earlier Hub design to the operator, and takes nothing from it but the terms Hub and node. It authorizes no release or publication.

The CLI lives in `constellation-works/constellation-cli`. The workspace manifest checks it out at `codebases/constellation-cli`.

## Read the design

- [Invocation](2_design.md#invocation) has the command tree, the verbs and which commands need `--confirm`.
- [The home directory](2_design.md#the-home-directory), [identity](2_design.md#identity) and [the registry](2_design.md#the-registry) cover the files, their owners, the id and the tables.
- [Hubs](2_design.md#hubs), [nodes](2_design.md#nodes), [templates](2_design.md#templates) and [tools](2_design.md#tools) give each command's defaults and steps.
- [Repeat runs, failures and collisions](2_design.md#repeat-runs-failures-and-collisions) is the table of what happens when something is already there or goes wrong.
- [Walkthroughs](2_design.md#walkthroughs) cover a fresh machine, existing repositories and tools, a resumed setup, a second machine, and two Hubs with a shared dependency.
- [Rust structure and template fit](2_design.md#rust-structure-and-template-fit) and [tests](2_design.md#tests) say how it is built.
- [Design choices](4_decisions.md) records the standing choices and their costs.
- [What was checked](2_design.md#what-was-checked) separates what was read from what was assumed.
