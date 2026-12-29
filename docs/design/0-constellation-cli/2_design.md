---
title: "Design: the Constellation CLI"
owner: claude
created_date: 2026-12-13
updated_date: 2026-12-29
last_validated: 2026-12-13
status: Accepted
feature: constellation-cli
type: design
doc_role: design
delivery:
  - id: S1
    name: Home, status, tools and the guide
    workspaces: [constellation-cli]
  - id: S2
    name: Hubs, identity and templates
    workspaces: [constellation-cli]
  - id: S3
    name: Nodes, dependencies and parent Hubs
    workspaces: [constellation-cli]
  - id: S4
    name: Catalogs and plugin discovery
    workspaces: [constellation-cli]
summary: "Commands, files, identity, registry tables, tool, template and plugin boundaries, failure behaviour, Rust structure and delivery stages for the constellation command."
---

# Design: the Constellation CLI

`constellation` is one Rust program that sets up a machine, its Hubs and their nodes, and manages verified releases. Orbit is the first supported release source. It records what it set up in a SQLite registry and reports what is still missing, so an agent can finish the job with the user. Terms follow DM-05: a **Hub** is a workspace that coordinates others, a **node** is a workspace taking part in a Hub.

The examples use an invented user, Ada, with a Hub called `workshop`. Command output is illustrative.

## Contents

- [Four rules the rest follows](#four-rules-the-rest-follows)
- [Invocation](#invocation)
- [The home directory](#the-home-directory)
- [Identity](#identity)
- [The registry](#the-registry)
- [Hubs](#hubs)
- [Nodes](#nodes)
- [Templates](#templates)
- [Tools](#tools)
- [Plugins and catalogs](#plugins-and-catalogs)
- [Status and resumed setup](#status-and-resumed-setup)
- [Repeat runs, failures and collisions](#repeat-runs-failures-and-collisions)
- [Walkthroughs](#walkthroughs)
- [Rust structure and template fit](#rust-structure-and-template-fit)
- [Tests](#tests)
- [Delivery stages](#delivery-stages)
- [What waits](#what-waits)
- [Operating boundaries](#operating-boundaries)
- [What was checked](#what-was-checked)

## Four rules the rest follows

1. **The CLI coordinates and each tool keeps its own files.** It never writes inside `~/.orbit`, `.orbit/`, `~/.scribe`, `canon.toml` or a provider's settings. Where a tool needs setting up, the CLI runs that tool's own command or prints it as the next step.
2. **Setup state is computed, never remembered.** `constellation status` inspects what exists and lists what is missing. No wizard position is stored, so a setup that stopped yesterday resumes from whatever is true today.
3. **Every command converges.** Each step checks before it acts. Running a command a second time finishes what the first left undone and changes nothing else.
4. **The CLI never asks a question.** Every answer is a flag. The agent asks the human, which keeps one code path for people, agents and scripts. A person alone at a terminal pays for this by typing flags.

One more rule covers everything fetched from elsewhere. **Whatever the CLI brings onto the machine is checked against a digest before it is used, and is then kept unchanged.** That holds for a tool's binary, a template and a plugin.

## Invocation

One program, `constellation`, with nouns for the things it manages. This is the form [STD-01](../../standards/STD-01-cli-surface/STD-01.md) §R1 requires, and the CLI uses it throughout (see [the choices](1_overview.md#accepted-defaults)).

```text
constellation init                      create the home directory
constellation status                    what exists and what to do next

constellation hub      init | add | list | show | update | remove
constellation node     init | add | list | show | update | remove
constellation template add | list | show | remove
constellation tool     install | uninstall | list | show | upgrade
constellation catalog  add | list | show | fetch | remove
constellation plugin   search | show | install | uninstall | list | upgrade

constellation mcp                       serve the leaf commands to an agent as tools
```

| Verb | Meaning on every noun |
|---|---|
| `init` | Create something new on disk and record it |
| `add` | Record something that already exists, changing as little of it as possible |
| `list`, `show` | Report many records, or one. They write nothing |
| `update` | Change fields of a record |
| `remove` | Forget a record. The user's files stay |
| `install`, `uninstall` | Put a program on the machine, or take off one this CLI installed |
| `upgrade` | Move an installed program to a newer version |

For one release, `hub register`, `node register` and `template register` forward to `add` with a warning. The corresponding MCP tools keep the `_register` names as deprecated aliases of `hub_add`, `node_add` and `template_add`. Stored workspace origins and JSON action values stay unchanged. The MCP surface otherwise offers one tool per callable leaf command (every command with no subcommands) and none for the root, for `mcp` itself, for the generated `help`, or for a grouping noun (`hub`, `node`, `template`, `tool`, `catalog`, `plugin`) on its own; `completions` is the one exception to the shared handler, taking its own `CompletionArgs` and running a direct closure instead of mapping its arguments to `Command`.

`update` and `upgrade` are separate on purpose. STD-01 §R2 requires one meaning for a verb across nouns, and `hub update` already means editing fields. This departs from the outline, which had `tool update --all`.

Global flags are accepted before or after the subcommand: `--root <dir>` (the home directory), `--json`, `--format auto|table|json`. Every mutating command also takes `--dry-run`, which prints its steps and writes nothing.

`--tool` and `--dependency` repeat (`--tool canon --tool scribe`) as STD-01 §R3 requires. A comma-separated value is accepted in the same flag.

| Needs `--confirm` | Without it |
|---|---|
| `hub remove`, `node remove`, `template remove`, `catalog remove`, `tool uninstall`, `plugin uninstall` | Refuses and changes nothing |
| `tool upgrade --all`, `plugin install`, `plugin upgrade` | Prints what it would do and exits 0 |

## The home directory

`constellation init` creates the home directory. The path is `--root`, else `CONSTELLATION_ROOT`, else `~/.constellation`.

```text
~/.constellation/
├── config.toml                  the user's choices. Written once, then only read
├── registry.db                  SQLite. Owned by the CLI and rebuildable
├── audit.jsonl                  one line per mutating command
├── bin/                         one link per managed tool. The user adds this to PATH
├── tools/<tool>/<version>/      managed binaries, each with a receipt
├── templates/sha256-<digest>/   registered templates, each an unchanging snapshot
├── skills/constellation-guide/  the guide skill. Shipped files match the binary
├── skills/constellation-guide.saved/  previous bytes of replaced guide files
├── catalogs/<name>/             fetched plugin catalogs. Safe to delete
└── staging/                     temporary source fetches and setup recovery records
    └── template-files/          ownership records for partial workspace template files
```

Source fetches in `staging/` can be recreated. Remove only fetch data that no
command is using. After an interrupted `hub init` or `node init`, keep
`staging/template-files/` and rerun the same command with the same home and
workspace. The retry uses those ownership records to remove abandoned
`.cw-staged.*.partial` files it can verify. Deleting the records can leave
partial files behind on retry.

| Path | Owner | On a repeat `init` |
|---|---|---|
| `config.toml` | The user | Left alone, even when it differs from the defaults |
| `registry.db` | The CLI | Migrated to the binary's schema |
| `skills/constellation-guide/` | The CLI's shipped files; anything else is the user's | A shipped file that differs from the binary's copy is saved, then replaced. Nothing is deleted |
| `skills/constellation-guide.saved/` | The user | Gains a copy before a guide file is replaced. Never pruned |
| `bin/`, `tools/`, `templates/`, `catalogs/`, `staging/` | The CLI | Left alone |

`init` never edits a shell profile. It prints the line that adds `~/.constellation/bin` to `PATH`, and `status` keeps saying so until it is there.

`config.toml` holds defaults and nothing the registry records.

```toml
[defaults]
branch = "main"                       # base branch for new workspaces
tools = []                            # tools a new Hub uses unless --tool says otherwise
hub_template = "constellation-hub"    # used by hub init unless --template says otherwise
node_template = "constellation-node"  # used by node init unless --template says otherwise

[skill]
link = true                           # link the guide into each provider's skills folder
```

**The guide skill.** The skill source lives in the CLI's repository and is compiled into the binary. `init` writes it to `skills/constellation-guide/` and links that directory into each detected provider's user skills folder, such as `~/.claude/skills/constellation-guide`. A link target that exists and is not this CLI's link is left alone and reported. A refresh deletes nothing: the directory's location does not show who wrote a file in it (STD-03 §R29), so an entry the binary does not ship is left in place. A listed extra entry gets its own `kept` step only when it does not obstruct a shipped file: a folder with no shipped file inside gets one step for the whole folder, not one per entry, and a name that is not UTF-8 gets none. A file or link at a directory prefix of shipped files, such as `references`, stays in place without its own extra-entry step; each blocked shipped file instead gets a `kept` step whose detail names the obstruction (`home/init.rs:write_guide_file`). Before a differing shipped file is replaced, its bytes are copied to `skills/constellation-guide.saved/<file>.<sha256>`, outside the linked directory. A file that cannot be read or saved is left alone. Nothing is destroyed, so `init` takes no `--confirm`. Under `--root` or `CONSTELLATION_ROOT` no link is made unless `--skill-dir <dir>` names where, because a scoped run must not write outside its scope (STD-01 §R28).

The skill has seven parts, each within the size limits of [STD-11](../../standards/STD-11-agent-context/STD-11.md).

| File | What the agent gets from it |
|---|---|
| `SKILL.md` | When to load. First step: run `constellation status --json` and work through `next` |
| `references/glossary.md` | Hub, node, parent Hub, root Hub, division, tool, template, plugin, catalog |
| `references/setup.md` | The questions to ask the user and the command each answer feeds |
| `references/recovery.md` | The remaining error codes and the command that fixes each |
| `references/recovery-store.md` | The home directory and registry error codes and the command that fixes each |
| `references/recovery-tool-installs.md` | The tool install error codes and the command that fixes each |
| `references/recovery-templates.md` | The template error codes, and the route for a registered template whose source holds credentials |

## Identity

Constellation owns workspace identity. Every Hub and node has one Constellation id, made once and never changed. It does not depend on Orbit, on the workspace's name, on where the checkout sits or on which Hub it is in.

**The id.** `cws_` followed by a 26-character ULID, for example `cws_01JF4T7Q2M8XK3V9B6N5RDWHPA`. It is generated on the machine that first creates or registers the workspace, with no coordination. Every command accepts a name or an id and prints both (STD-01 §R32).

**Where it lives.** The id is written into the workspace itself, in `constellation.toml` at its root. That file is committed with the repository, so the id travels wherever the repository goes. Every workspace has this file. A Hub's copy also carries its membership.

```toml
# toolkit/constellation.toml, a node
schema = 1

[workspace]
id = "cws_01JF4T9C5H2YD7M4Q8Z3KXWNEB"
name = "toolkit"
description = "Shared crates"

[origin]
template = "constellation-node"
digest = "sha256:9a4e21f7c3b5d1e8a6f4027b9d3c5e1f8a2b4d6c0e9f7a5b3d1c8e6f4a2b0d97"
```

```toml
# workshop/constellation.toml, a Hub
schema = 1

[workspace]
id = "cws_01JF4T7Q2M8XK3V9B6N5RDWHPA"
name = "workshop"
description = "Ada's product workspaces"

[hub]
division = "studio"
tools = ["canon", "scribe"]

[[node]]
id = "cws_01JF4T9C5H2YD7M4Q8Z3KXWNEB"
name = "toolkit"
path = "codebases/toolkit"
remote = "git@example.com:ada/toolkit.git"
branch = "main"

[[node]]
id = "cws_01JF4TB81R6PG9S2V5A7MJQYTC"
name = "lantern"
path = "codebases/lantern"
depends_on = [{ id = "cws_01JF4T9C5H2YD7M4Q8Z3KXWNEB", name = "toolkit" }]
```

A Hub's manifest names each node by id. The name beside it is for readers and for the case where the id is unknown on this machine. `path` is written when the node sits inside the Hub and left out otherwise, so a manifest never carries one person's absolute paths.

**How an id is found.** `init` always makes a new one. `add` looks in this order and stops at the first answer.

1. The workspace's own `constellation.toml`.
2. An entry in its Hub's manifest. The entry whose `path` resolves inside the Hub to this directory wins. Failing that, the first entry in manifest order whose `remote` equals the directory's sanitized `origin`: its Git `origin` URL with credentials removed, which means the HTTP(S) user name and password, or the SSH password. An SSH user name stays, so `ssh://git:<password>@example.com/hub.git` compares as `ssh://git@example.com/hub.git`. An entry with no `path` can match only by remote. An entry whose `path` is refused (absolute, containing `..`, itself a link, or resolving outside the Hub or to the Hub itself) is skipped for both, so the remote never supplies it an id.
3. A registry row for this exact path.
4. Nothing matched, so a new id is made and written to the workspace.

`add --dry-run` says which of the four applied.

`hub add` uses the same eligibility to choose which listed nodes it registers. It registers a node only when its `path` resolves inside the Hub to a directory that exists on this machine, and it takes that node's id from the manifest. A node with no `path`, a node with a refused `path`, and a node whose directory is absent are reported and not written. A node with no `path` is registered by `node add <path> --hub <hub>`, which matches it by remote as step 2 describes. A refused `path` gives the node no id from the manifest.

| Situation | What happens to identity |
|---|---|
| The repository is cloned on a second machine | The clone carries `constellation.toml`. `add` there reads the same id |
| The registry is lost or the machine is rebuilt | `hub add` on each Hub restores each node whose manifest `path` resolves inside the Hub to a directory that exists on this machine, with the id the manifest gives it. A node with no `path` is not restored by `hub add`. When its clone's sanitized `origin` (credentials removed, as step 2 defines) equals the entry's `remote`, `constellation node add <path> --hub <hub>` restores it with that id. A node with a refused `path` gets no id from its entry. A node with no `path`, a refused `path` or an absent directory is reported as `missing`; an absent directory is restored by a later `hub add` once it exists |
| The checkout moves to another directory | The id is in the moved directory. `add` at the new place, or `update --path`, sees the id already recorded at a path that no longer exists and re-points the row |
| The workspace is renamed | `update --name` rewrites the name in the workspace, in its Hub's manifest and in the registry. The id is unchanged |
| A node changes Hub, or leaves one | `node update --hub` or `node remove` edits manifests and the registry. The id stays in the workspace |
| A Hub becomes a node of a parent Hub | It keeps its one id. The parent's manifest lists that id like any other node's |
| A directory is copied, so two places claim one id | Registering the second is refused while the first still exists, naming both paths. `add --new-id` makes the copy a workspace of its own |
| Two machines each made an id before either was pushed | The two `constellation.toml` files conflict in Git, where it can be seen. After one is kept, `add` on the other machine adopts it, because the file in the workspace outranks the registry |
| `constellation.toml` is deleted from a node | Step 2 recovers the id when the node's manifest entry is eligible, and step 3 when the registry has its row. The file is written again |
| A manifest names a node id whose directory holds a different id | That node is refused and reported. Nothing is rewritten until the user chooses which file is right |
| The same name is used by two workspaces with different ids | Names are unique in one registry. The second is refused, naming both, and one is renamed with `update --name` |

**Orbit is mapped, not relied on.** A workspace that Orbit also knows has a separate binding from its Constellation id to Orbit's `ws_<name>`. The binding is kept only in the registry, because it is a fact about this machine's Orbit, and it can be found again by asking Orbit which workspace sits at that path. Orbit's id never appears in a manifest and is never used as a key.

| Orbit event | Effect on Constellation |
|---|---|
| The Orbit workspace is renamed | `status` re-reads the binding by path. The Constellation id and name are unchanged |
| The Orbit workspace is removed | The binding fails its check. The workspace keeps its identity and stops being operational |
| Orbit already has a workspace at the path | It is adopted as the binding, whatever its name |
| Orbit already uses the name at another path | Binding is refused with both paths. The user runs `orbit workspace init --name <other>` there (with `--root <registry>` in a scoped run), and the next run adopts it |

**Identified and operational are separate states.** A workspace is *identified* once it has an id and a registry row. It is *operational* once Orbit is bound to it. Orbit is required for the second and has no part in the first ([Orbit and operational workspaces](#orbit-and-operational-workspaces)).

## The registry

`registry.db` is this machine's index of Hubs, nodes, templates, tools, catalogs and plugins. Tables are `STRICT`, and migrations are the template's append-only list keyed on `PRAGMA user_version`.

| Table | One row is | Key columns and constraints |
|---|---|---|
| `workspace` | A workspace this machine knows | `id` primary key, the Constellation id. `name` unique. `path` unique, absolute and canonical. `remote`, `branch`, `description`. `origin` is `init` or `register`. `state` is `pending` or `ready`. `template` and `template_digest` say what `init` copied |
| `orbit_binding` | This machine's Orbit workspace for one workspace | `workspace_id` primary key, references `workspace`. `orbit_workspace` unique. `bound_at` |
| `hub` | A workspace that is a Hub | `workspace_id` primary key, references `workspace`. `division` references `division`, nullable |
| `division` | A named group of Hubs | `name` primary key, at most eight lowercase letters or digits. `description` |
| `membership` | A node in a Hub | `hub_id`, `node_id`, `joined_at`. `node_id` unique, so a node has one Hub. `hub_id <> node_id` |
| `dependency` | One workspace needing another | `workspace_id`, `depends_on`. Primary key on both. No self-reference |
| `label` | Free metadata | `workspace_id`, `key`, `value`. Primary key on workspace and key |
| `template` | A registered template | `name` primary key. `kind` is `hub` or `node`. `source`, `revision` (null for a directory), `digest`, `summary`, `registered_at` |
| `workspace_tool` | A tool a workspace uses | `workspace_id`, `tool`, `state` (`pending` or `ready`) |
| `tool_install` | A tool this CLI installed | `tool` primary key. `version`, `path`, `digest`, `source_url`, `verified_by`, `previous_version`, `installed_at` |
| `catalog` | A plugin catalog the user added | `name` primary key, `url`, `origin` (`official` or `third-party`), `revision`, `added_at`, `fetched_at` |
| `plugin_install` | A plugin this CLI handed to a tool | `catalog`, `name`, `tool`, `version`, `source`, `revision`, `digest`, `verified_at`, `installed_at`. Primary key on catalog and name |

Three checks cannot be column constraints. Each runs inside the write transaction that would break it.

- **No cycle of Hubs.** Before a Hub becomes a node of another, its ancestors are walked. The insert is refused if the new parent is among its own descendants.
- **No cycle of dependencies.** The same walk over `dependency`.
- **A dependency must be a workspace this machine knows.** An unknown name is refused, with the registered names listed.

**The registry can always be rebuilt.** It decides nothing that is not written somewhere more durable.

| Rows | Rebuilt from |
|---|---|
| `workspace`, `hub`, `membership`, `dependency`, `label`, `division` | Each workspace's `constellation.toml`, by `hub add` and `node add` |
| `orbit_binding` | Asking Orbit which workspace sits at each path |
| `template` | The snapshots under `templates/`, each of which keeps its own record |
| `tool_install` | The receipts under `tools/` |
| `catalog` | The fetched catalogs under `catalogs/` |
| `plugin_install` | Not rebuilt. The tool that holds the plugin still lists it, and `plugin list` shows it as installed outside this CLI |

Where a manifest and the registry disagree, the manifest wins for identity, membership, names, dependencies and tools. The registry is only the authority for where a workspace sits on this machine.

## Hubs

```bash
constellation hub init workshop --tool canon --tool scribe --division studio \
  --description "Ada's product workspaces"
constellation hub add ~/code/umbrella --name umbrella
constellation hub list --division studio
constellation hub show workshop
constellation hub update workshop --description "Products and shared crates" --tool formation
constellation hub remove workshop --confirm
```

| `hub init` flag | Default |
|---|---|
| `<name>` | Required. Lowercase letters, digits and hyphens |
| `--path <dir>` | `./<name>` under the current directory |
| `--template <name>` | `defaults.hub_template`, which starts as the built-in `constellation-hub` |
| `--tool <tool>` | `defaults.tools` from the config. Orbit is always used and is never listed |
| `--division <name>` | None. An unknown division is created |
| `--without-orbit` | Off. With it the Hub is created and identified, and Orbit is bound later |
| `--description`, `--remote`, `--branch`, `--label key=value` | Empty, empty, `defaults.branch`, none |

**What `hub init` does, in order.** Each step is skipped when its result already exists.

1. Check everything that could refuse: the name and path are free, the template is registered and its snapshot matches its digest, each named tool is installed, and Orbit is installed and initialised unless `--without-orbit` is given. Stop here before writing anything.
2. For a new Hub, make the Constellation id and reserve the id, name and path in the registry as a `pending` row. A retry preserves the existing row's state.
3. Create the directory, run `git init`, and copy the [template](#templates) snapshot.
4. Write `constellation.toml` with the id, and the generated block of `INDEX.md`. From this step the Hub is identified.
5. Bind Orbit: adopt the Orbit workspace at this path, or run `orbit workspace init --name <name> --base-branch <branch>`. From this step the Hub is operational.
6. For each tool, do what the [workspace table](#what---tool-does-in-a-workspace) says.
7. Mark the row `ready` if it has an Orbit binding, or `pending` if it does not, and print what was written and what remains.

Identity is written at step 4 and Orbit is bound at step 5, so a failure in Orbit never costs the Hub its id. An interruption before the final state write leaves a new reservation `pending`; a retry of an existing `ready` row can leave it `ready`. A successful run without a binding, such as a new Hub set up with `--without-orbit`, remains `pending` until a later setup binds it. The command never commits. The user reviews the tree first, as the template's own `init.sh` does.

**The built-in template, `constellation-hub`.**

```text
workshop/
├── AGENTS.md            what this Hub is and where its rules live
├── CLAUDE.md            one line importing AGENTS.md
├── README.md
├── INDEX.md             a generated list of nodes inside a marked block
├── constellation.toml   the Hub's id and manifest, written by the CLI
├── .gitignore           ignores codebases/, /tmp/ and /worktrees/. Orbit adds .orbit/
├── artifacts/
│   └── README.md        folder rule for finished results and proposals
├── codebases/           one directory per node, each its own repository
└── docs/
    ├── README.md
    ├── domain/glossary.md
    ├── design/
    └── runbooks/
```

This is the shape of the existing private umbrella, reduced to what an empty Hub needs. Nodes are separate repositories under an ignored `codebases/`, never a monorepo.

A new Hub tracks finished results and proposals for the Hub's owner under `artifacts/`, following the folder rule in [`templates/constellation-hub/artifacts/README.md`](../../../templates/constellation-hub/artifacts/README.md). The template ignores `tmp/` and `worktrees/` only at the Hub root and leaves both directories for users to create as needed. Adopting an existing Hub adds neither the artifacts guide nor the ignore rules.

**`hub add` adopts a workspace that exists.** It finds or makes the id as [Identity](#identity) describes and reads an existing `constellation.toml` to restore the registry rows it describes. It creates a missing manifest or rewrites an existing one when the reconciled manifest differs; conflicting supplied fields are refused. Among the supplied fields, the one exception is `--name` under `--new-id`: a copy that takes an id of its own may name itself differently from the name in its copied manifest, while a conflicting description, division or label is still refused. It binds Orbit as step 5 does and scaffolds nothing. It synchronizes the generated block of an existing `INDEX.md` only when the markers are present; a missing or unmarked index is left alone.

**`hub update`** changes `--name`, `--path`, `--description`, `--remote`, `--branch`, `--division`, `--label` and adds tools with `--tool`. A partial update changes only the fields given. Taking a tool away from a workspace is not offered ([what waits](#what-waits)).

**`hub remove`** deletes the registry rows for the Hub and its memberships. Its files, its `constellation.toml` and its Orbit workspace stay. A later `hub add` on the same path restores it with the same id.

**A division** is a name shared by several Hubs. It filters `hub list`, appears in `status`, and has no other behaviour. It borrows Formation's word, where a division is the set of workspaces under one chief, so a Hub's division can name the chief that commands it. A division is not a parent Hub. A parent Hub is a real workspace with its own repository and records, made by registering one Hub as a node of another ([nodes](#nodes)).

### What `--tool` does in a workspace

| Tool | The CLI does | The CLI prints as a next step | Counted done when |
|---|---|---|---|
| Orbit (always) | Binds the workspace, running `orbit workspace init --name <name> --base-branch <branch>` when Orbit has none at the path | `cd <path> && orbit workspace init --mcp` for agent access, which edits client files the user should review | Orbit lists a workspace at this path |
| Scribe | Nothing | `scribe init --provider <p> --target <path>`, which adds hooks to the project's provider settings | Scribe's init receipt is in the workspace |
| Canon | Nothing | `cd <path> && canon adopt <ids> --canon-url <url> && canon sync && canon check`. Which standards to adopt is the user's choice | `canon.toml` is in the workspace |
| Formation | Writes `docs/domain/formation-house.md`, an empty house file, and names it in `AGENTS.md` | `formation init`, once per machine | The house file exists |

Orbit's is the only tool command the CLI runs in a workspace. The others change provider settings or need a choice, so they are handed to the user and the agent as exact commands.

A tool named in `--tool` must be installed, by this CLI or by any other means. If it is not, the command stops at step 1 and prints the `tool install` command. Tools named on a Hub apply to nodes created in it, unless the node's own `--tool` says otherwise.

### Orbit and operational workspaces

A Hub coordinates through Orbit, so a Hub without Orbit can be described but cannot run anything. The default is therefore to refuse, at step 1, before the registry or the disk changes.

```text
$ constellation hub init workshop
error: Orbit is not installed, and a Hub needs it to operate
  run: constellation tool install orbit
  or:  pass --without-orbit to create the Hub now and bind Orbit later
$ echo $?
1
```

```json
{"error": "Orbit is not installed, and a Hub needs it to operate", "code": "orbit_absent", "hint": "constellation tool install orbit"}
```

When the program is installed but never initialised, the code is `orbit_not_ready` and the message names the `orbit init` command with its two required flags. In a `--root` or `CONSTELLATION_ROOT` run the command carries `--root <registry>`, shell-quoted: the same registry binding checks (`ORBIT_ROOT` inside the home, else `<home>/orbit`), so following it never sets up the user's own `~/.orbit`. The `orbit workspace init --mcp` step after binding and the name-taken remedy are spelled the same way. Unscoped, the commands stay bare.

`--without-orbit` is the explicit other path. The Hub gets its id, its files and its registry row, and step 5 is left undone.

```text
$ constellation hub init workshop --without-orbit
created     /Users/ada/workshop   from constellation-hub, nothing committed
identified  workshop  cws_01JF4T7Q2M8XK3V9B6N5RDWHPA
not operational: Orbit is not bound
NEXT    constellation tool install orbit
NEXT    constellation hub init workshop        binds Orbit and finishes
```

Running the same command again without the flag binds Orbit and changes nothing else. The same flag and the same two states apply to `hub add`, `node init` and `node add`.

## Nodes

```bash
constellation node init toolkit --hub workshop
constellation node init lantern --hub workshop --dependency toolkit
constellation node add ~/code/atlas --hub fieldnotes --dependency toolkit
constellation node list --hub workshop
constellation node show lantern
constellation node update lantern --dependency toolkit --label tier=product
constellation node remove lantern --confirm
```

| `node init` flag | Default |
|---|---|
| `<name>` | Required |
| `--hub <hub>` | The Hub whose directory contains the current directory. Required otherwise |
| `--path <dir>` | `<hub>/codebases/<name>` |
| `--template <name>` | `defaults.node_template`, which starts as the built-in `constellation-node` |
| `--dependency <workspace>` | None. Repeats |
| `--tool <tool>` | The Hub's tools |
| `--without-orbit` | Off |
| `--description`, `--remote`, `--branch`, `--label key=value` | Empty, empty, the Hub's branch, none |

`node init` follows the same seven steps as `hub init`. Its built-in template, `constellation-node`, is the smallest that meets the project-docs standard's start: `AGENTS.md`, `CLAUDE.md`, `README.md`, `docs/README.md` and `docs/design/`. Step 4 writes the node's own `constellation.toml` and adds or updates its entry in the parent Hub's manifest. It also synchronizes the generated block of the parent Hub's `INDEX.md` when the file exists and has the markers; it leaves a missing or unmarked index alone.

**`node add`** records an existing repository as a node. It creates the repository's `constellation.toml` when missing and rewrites it when the reconciled manifest differs; conflicting supplied fields are refused. It also writes whatever `orbit workspace init` writes when Orbit has no workspace at the path. As with `node init`, it adds the node to the parent Hub's manifest, creating that manifest from the registry when it is missing and rewriting an existing one when reconciliation changes it. It synchronizes an existing, marked parent `INDEX.md` whether or not the manifest is written, leaving a missing or unmarked index alone. `--new-id` gives a copied directory an identity of its own, and with it `--name` may differ from the name in the copied `constellation.toml`. A conflicting description or label is still refused; a label conflicts when the copied file holds its key with another value. `--division` is a `hub add` flag only, so `node add` refuses it as a usage error.

**Registering a Hub as a node makes a parent Hub.** `constellation node add ~/workshop --hub portfolio` adds `workshop` to `portfolio`. `workshop` stays a Hub with its own nodes and keeps its one id. The cycle check refuses a Hub that would become its own ancestor. Joining a parent grants nothing: the registry records membership, and authority stays where DM-05 puts it.

**A dependency** says one workspace needs another, such as a product needing shared crates. It may cross Hubs. In the first release it is recorded by id, shown both ways (`node show toolkit` lists what depends on it) and checked for cycles. Nothing else reads it yet.

**`node update --hub <other>`** moves a node to another Hub. Its id, name and path are unchanged, which is the stable identity DM-05 asks for. `node remove` takes it out of the registry and the Hub's manifest and leaves its files and its `constellation.toml`.

## Templates

A template is a directory tree that `hub init` or `node init` copies into a new workspace. Two are built into the program, and a user can register their own from any directory or Git repository. `template list`, `add` and `show` are in the first release, with `remove` beside them.

```bash
constellation template list
constellation template list --kind node
constellation template show rust-cli
constellation template add studio-hub ~/templates/studio-hub --kind hub \
  --summary "Our Hub layout with release runbooks"
constellation template add rust-cli \
  git+https://github.com/constellation-works/rust-cli-template#agent-main --kind node
constellation template add studio-hub ~/templates/studio-hub --refresh
```

### The two paths

**The Constellation default** needs no flag. `hub init` uses the built-in `constellation-hub` and `node init` uses `constellation-node`, the layouts shown under [Hubs](#hubs) and [Nodes](#nodes).

```bash
constellation hub init workshop
constellation node init toolkit --hub workshop
```

**A template of the user's own** is registered once and then named.

```bash
constellation template add studio-hub ~/templates/studio-hub --kind hub
constellation hub init fieldnotes --template studio-hub

constellation template add rust-cli \
  git+https://github.com/constellation-works/rust-cli-template#agent-main --kind node
constellation node init lantern --hub workshop --template rust-cli
```

```text
$ constellation template add rust-cli git+https://github.com/constellation-works/rust-cli-template#agent-main --kind node
resolved    agent-main to 2b51a84dd46992aa072bab79bdcb19720c7e7bae
registered  rust-cli (node)  sha256:6c1f04d2…e2a9
stored      ~/.constellation/templates/sha256-6c1f04d2…e2a9   read-only

$ constellation node init lantern --hub workshop --template rust-cli
created     /Users/ada/workshop/codebases/lantern   from rust-cli sha256:6c1f04d2…e2a9, nothing committed
identified  lantern  cws_01JF4TB81R6PG9S2V5A7MJQYTC
bound       orbit workspace ws_lantern
recorded    node lantern in workshop
NEXT    bash scripts/init.sh lantern --kind cli      the template's own setup, run in the new directory
```

The second example assumes the Rust CLI template carries the manifest shown below. Without one its tree is still copied, and the user runs its setup script from its own README.

A user who wants their own template every time sets it once in `config.toml`.

```toml
[defaults]
hub_template = "studio-hub"
node_template = "constellation-node"
```

### What a template may contain

A template is files. It runs nothing when it is registered or used.

- **No manifest is needed.** Any directory or repository can be registered, with `--kind` and `--summary` given on the command. Its files are then copied as they are.
- **An optional manifest**, `constellation-template.toml` at the template's root, supplies the same facts and two more: which files have placeholders filled in, and which commands to print afterwards. The manifest itself is not copied.

```toml
schema = 1
kind = "node"
summary = "A Rust command-line project that meets the standards"
substitute = ["README.md", "AGENTS.md"]
next = ["bash scripts/init.sh {{name}} --kind cli"]
```

| Placeholder | Filled with |
|---|---|
| `{{name}}`, `{{id}}` | The new workspace's name and Constellation id |
| `{{description}}`, `{{branch}}` | The values of those flags |
| `{{hub}}` | The Hub's name. In a Hub template, its own |

Placeholders are filled only in the files `substitute` names. Without a manifest nothing is substituted. A value is put in once: a placeholder it spells is left as text. Commands under `next` are printed as next steps with the placeholders filled, and are never run. That is how a template with its own setup script, such as the Rust CLI template's `scripts/init.sh`, is used without the CLI running someone else's code.

A description and a branch are free text, so a `next` command takes each as a literal POSIX shell word, single-quoted when a shell would read any of it specially. Write the placeholder bare: `--description {{description}}`, not `--description "{{description}}"`. Such a value is left as its placeholder and given escaped in the step's `why` when it holds a control character, or when the command holds a quote, backslash, backtick, `$`, `#` or `<`.

### Snapshots

Templates, catalogs and plugin sources use the same bare Git object reader. It fetches a commit without a checkout, content filters, hooks or submodule initialization. A template preserves relative links inside its selected subtree and refuses links outside it. Plugin roots refuse links. A Git template source check uses a temporary tree under `staging/templates/`, removes its own tree on success or failure, and leaves shared staging directories and the snapshot mapping alone. It creates those directories if needed, so it requires a writable home.

A registered template is an unchanging snapshot. Registering reads the source once and from then on `init` uses only the snapshot.

| Property | How it is met |
|---|---|
| Pinned source | A Git reference such as a branch is resolved to a full commit at registration. The commit is recorded and shown from then on. A directory has no commit, so its digest is its pin |
| Content digest | A SHA-256 over the tree: every path in sorted order with its kind, its executable bit, a link's target, and the hash of a file's bytes. Two trees with the same digest are the same template |
| Immutable | The snapshot is stored under `templates/sha256-<digest>/` with every file read-only. Nothing edits it. A different tree gets a different directory |
| Checked at use | `init` computes the snapshot's digest again before copying. A mismatch is refused as `template_corrupt` |
| Offline reuse | `init` needs no network and never reads the source again |
| Explicit refresh | Only the following command replaces the registered snapshot mapping after reading the source again: `template add <name> <source> --refresh`. It stores a new snapshot and points the name at it. Workspaces already made keep the digest they were made from |
| Reproducible | A workspace records the template's name and digest in its `constellation.toml`. Registering the same commit on another machine gives the same digest, and `--digest sha256:<hex>` makes registration fail unless it does |

A snapshot no name points to any more is deleted at the refresh or removal that orphaned it. Each snapshot keeps a small record beside it with its name, source, revision and digest, which is how the registry's `template` rows are rebuilt.

The built-in templates are compiled in and have no rows. They have digests too, shown by `template show`, and change only with a release of the program.

### Source, intended use and conflicts

`template list` answers all three at a glance.

```text
$ constellation template list
TEMPLATE            KIND  ORIGIN      SOURCE                                                      DIGEST    SUMMARY
constellation-hub   hub   built-in    this program                                                1d7c0b6a  An empty Hub with docs and a manifest
constellation-node  node  built-in    this program                                                9a4e21f7  A repository with agent guide and docs
studio-hub          hub   registered  /Users/ada/templates/studio-hub (source has changed)        b30d6e12  Our Hub layout with release runbooks
rust-cli            node  registered  git+https://github.com/…/rust-cli-template @ 2b51a84dd469   6c1f04d2  A Rust command-line project that meets the standards
```

| Question | Where the answer is |
|---|---|
| Where did it come from? | `ORIGIN` and `SOURCE`. A Git source always shows the commit it was pinned to |
| What is it for? | `KIND`, which is `hub` or `node`, and `SUMMARY` |
| Is it what I registered? | `DIGEST`. It changes only on `--refresh` |
| Has the source moved on? | A directory source is compared by digest and marked `source has changed`. A Git source is compared only when `template show --check-source` asks, since that needs the network. Neither changes the snapshot |
| What will it write? | `template show --files` lists every file |
| What could run later? | `template show` marks executables, CI workflow files and agent instruction files, since those act after setup even though nothing runs during it |

`template show <name> --check-source` validates the saved Git address even
for templates registered by older versions. Embedded credentials cause
`template_source_invalid` before the check creates a staging directory or
contacts Git. For an accepted address, the check compares the staged tree
with the registered digest and discards the temporary copy. It leaves the
registration and snapshot unchanged.

```text
$ constellation template show rust-cli
TEMPLATE     rust-cli
KIND         node
ORIGIN       registered 2026-12-13
SOURCE       git+https://github.com/constellation-works/rust-cli-template
REVISION     2b51a84dd46992aa072bab79bdcb19720c7e7bae (agent-main when registered)
DIGEST       sha256:6c1f04d2…e2a9, snapshot verified
FILES        214, of which 9 executable, 2 CI workflows, 2 agent instruction files
SUBSTITUTES  README.md, AGENTS.md
NEXT         bash scripts/init.sh {{name}} --kind cli
```

| Conflict | Behaviour |
|---|---|
| The name is already registered from the same source | Reports `unchanged`, and says so if the source has moved. Only `--refresh` takes a new snapshot |
| The name is already registered from a different source | Refused, naming the existing source. The user picks another name |
| The name starts with `constellation-` | Refused. That prefix belongs to the built-in templates, so a registered template can never pass for one |
| The template holds `constellation.toml` | Refused at registration. That file is one workspace's identity, so the source is a copied workspace and not a template |
| The template holds `.orbit/` or `.git/` | Those directories are left out of the snapshot and the digest, and the output lists them. They belong to Orbit and Git, which make their own in the new workspace |
| A link in the template points outside it | Refused at registration. A link that stays inside the template is kept as a link |
| `--digest` is given and the tree's digest differs | Refused. Nothing is stored |
| The name is already registered from the same source, and `--digest` or `--revision` names another digest or commit than its snapshot's | Refused. Nothing is stored. Only `--refresh` reads the source again |
| `hub init` names a `node` template, or the reverse | Refused, listing the templates of the right kind |
| The template has no manifest and no `--kind` | Refused, asking for `--kind` |
| A template file is also one `--tool` would write | The template's file stays. The other is skipped and reported, by the rule that an existing file is never overwritten |
| The target directory is not empty | Refused, as for any `init`. A template is never laid over existing content |

`--dry-run` on `hub init` or `node init` lists every file the template would create, before anything is written.

### Distribution

| Reach | How | When |
|---|---|---|
| Everyone | The two built-in templates ship inside the program and change only with a release | First release |
| One person | A directory, or a Git repository registered by its address. A repository can hold several templates, picked with `--subdir` | First release |
| A team sharing a Hub | The Hub's manifest lists the templates the team uses, with source, commit and digest. `status` then prints the `template add` command, digest included, for any that are missing on this machine | First release |
| Anyone, by search | Template entries in a catalog, found like plugins and kept apart as `official/` and third-party in the same way | With [catalogs](#plugins-and-catalogs), after S4 |

```toml
# in the Hub's constellation.toml
[[template]]
name = "rust-cli"
kind = "node"
source = "git+https://github.com/constellation-works/rust-cli-template"
revision = "2b51a84dd46992aa072bab79bdcb19720c7e7bae"
digest = "sha256:6c1f04d27b9e5a3381c0d4f6a2e8b7195d3c0f4e6a1b8d2c7f9e5a3b1d0c4e2a9"
```

A source may also be a path inside the Hub, such as `./templates/service`, so a team can keep its templates in the Hub's own repository. The `source`, `revision` and `subdir` are checked before `status` prints a command: a `./` source stays inside the Hub, any other is an address or an absolute path, the revision is a full commit id, and the subdirectory is a relative place without `..`. A value that fails is reported in the Hub's `template` check and gets no command; every value that is printed is shell-quoted, and a node's remote is cloned with `git clone --`. A template listed in a manifest is never registered automatically. Registering is the user's act, because the files it brings become the start of a repository, including the instructions its agents will read.

`template remove <name> --confirm` deletes the row and the snapshot. Workspaces already made from it are untouched. It is one command more than was asked for, and without it a name taken by mistake could never be freed.

## Tools

The four tools are fixed and compiled in: Orbit, Canon, Scribe and Formation. Their install recipes are code in the binary, never data fetched from a network.

```bash
constellation tool list
constellation tool show orbit
constellation tool install orbit
constellation tool install canon --version 0.2.0
constellation tool upgrade scribe
constellation tool upgrade --all --confirm
constellation tool uninstall formation --confirm
```

```text
$ constellation tool list
TOOL       STATE      VERSION  SOURCE          VERIFIED   NEXT
orbit      ready      0.60.0   managed         signature  -
canon      absent     -        -               -          constellation tool install canon
scribe     installed  0.5.0    external (npm)  -          scribe init --provider claude-code --target <project>
formation  absent     -        -               -          constellation tool install formation
```

| State | Meaning | How it is detected |
|---|---|---|
| `absent` | No program found | Looking up the name on `PATH`, then in `~/.constellation/bin` |
| `installed` | The program runs | `<tool> --version` exits 0. The first line gives the version |
| `ready` | The tool's own first-run setup is done | The tool's home directory exists, such as `~/.orbit` |

### Managed installs

`tool install` puts a release binary under the home directory, verified before it is ever run.

1. Resolve the version: `--version`, else the tool's latest release.
2. Download the release asset for this platform, the release's checksum list and that list's signature into a fresh private `tools/<tool>/.incoming-<id>/` using `curl`.
3. Verify the signature on the checksum list with the tool's compiled-in release key. Verify the asset's SHA-256 against the list. On failure stop and attempt to remove only this download directory.
4. Unpack Orbit's archive into the attempt's version directory, refusing entries outside it, or write the standalone executable there with mode `0700`. Inventory the payload.
5. Run the staged binary with `--version` under a deadline and a cleared environment. It must report the requested version.
6. Write `receipt.json` beside it. Record the tool, version, binary digest, release address, verification method, key and time. The `files` map covers every payload file by relative path and SHA-256. The `tree` digest also covers directories and execute bits. Recheck the completed inventory before publication.
7. Rename the whole version directory into an absent `tools/<tool>/<version>/`, then switch `bin/<tool>` by renaming a new link over the old one.
8. Record the registry row, prune superseded versions, and write the completion scripts.

If a step fails before the link switch in step 7 succeeds, the previous version remains active. A later failure while recording the installation, pruning old versions, or writing completion scripts is reported but leaves the new version linked. After clearing the cause of a completion-write failure, rerun `constellation tool upgrade <tool>` to reconcile completions with the active version; the tool may report that its version is unchanged.

| Tool | Platform asset | Signed checksum list |
|---|---|---|
| Orbit | `orbit-<target>.tar.gz` | `orbit-checksums.txt` |
| Scribe | `scribe-<target>` | `scribe-checksums.txt` |
| Formation | `formation-<target>` | `formation-checksums.txt` |
| Canon | `canon-<target>` | `canon-checksums.txt` |

Each list has a detached `.sig` file. The CLI trusts only the keys for the requested tool and requires the exact asset name in the signed list. See [release verification](4_decisions.md#each-tool-signs-its-own-releases).

### Ownership

A matching binary receipt identifies a managed executable. Pruning and uninstalling a version directory require a complete matching payload inventory as well. Old receipts, unreadable or altered trees, and abandoned attempts are kept and reported. An occupied destination without a matching receipt blocks installation. Ordinary failures clean up only the current attempt. After a hard stop a fresh attempt bypasses leftover stages. After publication a retry can relink the verified version.

| Found on the machine | Shown as | `install` | `upgrade` and `uninstall` |
|---|---|---|---|
| A binary under `tools/` with a matching receipt | `managed` | Reports `unchanged`, or installs the requested other version beside it | Act on it |
| A binary under `tools/` whose digest no longer matches its receipt | `managed, altered` | Refused until the user uninstalls the managed link. If an external installation remains on `PATH` after unlink, `install` refuses with `tool_external` before resolving the version or checking the retained directory; follow the `tool_external` row below. When a managed install is allowed (no external installation remains), a reinstall of the altered version is refused (`path_occupied`) until the retained directory is moved aside; an install of another version goes to its own directory and leaves the retained one in place | `uninstall` removes the managed link and keeps the altered version. `upgrade` is refused |
| A binary elsewhere: npm, Homebrew, cargo, `~/.orbit/bin`, `~/.local/bin` | `external (npm)` and so on, from its resolved path | All four tools are manageable, so no manageability refusal applies here: with only an external install, `tool_external` names the path, version and owner. It already satisfies every prerequisite | A named upgrade refuses the same way (`tool_external`); `upgrade --all` lists it with its owner's command and skips it. Uninstall checks dependencies first and can return `tool_needed`; if no dependency blocks it, a pure external install returns `tool_external` with the owner's command. If a confirmed managed uninstall removed the link but failed to remove its tree, a valid version marker lets a retry recheck each remaining version and finish registry cleanup, even when the registry row is missing or still names another version, while preserving an external replacement. A registry row without that marker cannot authorize deleting a surviving tree. If the tree is already gone and only the row remains, uninstall retries completion cleanup and deletes the row while preserving the external install |
| Both a managed and an external binary | Both, with the one `PATH` picks marked | Nothing to do | Act on the managed one only. `status` says which one runs |

**External installs are respected.** The CLI never moves, replaces, upgrades or removes a binary it did not install, including one installed with npm. It uses whichever binary `PATH` resolves, so the CLI and the user's shell always run the same program. A user who wants the managed install instead removes the external one with its owner's command and runs `tool install`.

Versions before #268 were different for three tools: Canon, Scribe and Formation were not yet manageable, so `tool install` and a named `tool upgrade` for them returned `tool_not_manageable` with the tool's own install command. Since #268 every recipe is manageable, and an external-only install of any of the four tools is refused as `tool_external` instead.

| Owner of an external install | Its own upgrade command |
|---|---|
| npm | `npm install --global <package>@latest` |
| Homebrew | `brew upgrade constellation-works/tap/orbit`. The tap has no formula for the other tools: the command is `brew upgrade <formula>`, and a note beside it says so |
| cargo | `make -C <checkout> install INSTALL_BIN_DIR="$HOME/.cargo/bin"`, with a note naming the repository `<checkout>` is a clone of: no tool is published on crates.io |
| The tool's updater | `orbit update`, `scribe update`, `formation update` |
| Canon by installer | Reinstall by the channel it came from |

A printed command carries no `#` note, because interactive zsh does not read one. What the user has to know stands outside it: in `note` for an upgrade, in `why` for a next step.

| Owner of an external install | Its removal command |
|---|---|
| npm | `npm uninstall --global <package>` |
| Homebrew | `brew uninstall constellation-works/tap/orbit`; `brew uninstall <tool>` for the other tools |
| cargo | `rm -- <path>` of the program in `~/.cargo/bin`, which `cargo install` and `make install` both put there; `cargo uninstall` does not know the second |
| Any other | `rm -- <path>` |

### Safe upgrade and removal

- **Upgrade** uses the eight install steps for the new version. The previous version's directory is kept, and `tool_install.previous_version` records it. `tool install <tool> --version <previous>` points the link back after checking that receipt. Prune older versions only when the entire tree matches a complete receipt. Report unverified versions and abandoned attempts as `kept`.
- **A rollback changes the binary only.** A tool may have migrated its own data on first run of the newer version. The command says so and names the tool's own guidance.
- **After an upgrade** the CLI prints the tool's follow-ups, such as `orbit workspace sync --all` and `orbit clock repair`. It does not run them.
- **Uninstall** first refuses while another installed tool needs the one being removed, as Formation needs Orbit. It removes the tool's completion scripts, writes a version marker, removes the managed link, removes only verified version directories and their empty parent, deletes the registry row, and clears the marker. A completion-removal failure leaves the managed binary available for a retry. If unlinking succeeds but tree removal fails, the marker lets a confirmed retry check ownership again and finish removing verified versions and the row, even when the registry row is missing or still names another version, without touching a replacement external link. Neither a marker nor a row proves ownership of a surviving tree. Dry runs and confirmed removals report uncertain versions, abandoned attempts and unrelated entries as `kept`. A partial removal can leave a version whose receipt no longer matches. A retry preserves that remainder. If an older uninstall already removed the managed link and tree but left the row, a retry removes the leftover completions and row without touching a replacement external link. If removing the marker itself fails after the row is gone, the command reports the error and a confirmed retry clears the marker. An install or upgrade that fetches a new version clears a leftover marker after verifying the download and before staging the payload inside the private `.incoming-<id>/` directory, so a marker from a finished uninstall never authorizes removing a later installation's tree. On the already-current and kept-receipt paths, which place no tree, it clears the marker before recording, pruning, or writing completions instead. Download and signature-verification failures happen before that clearance and leave the marker in place; a failure during placement itself, such as staging or publishing the tree, happens after it, so the marker is already cleared and no partial version tree remains. It never deletes a tool's data directory.
- **`upgrade --all`** lists what it would change and applies it only with `--confirm`. External installs are listed with their owner's command and skipped.

### Where the CLI stops

`tool install` puts the program on the machine and reports the first-run command as the next step. It does not run it.

| Tool | First-run command, run by the user or agent | Why it is theirs |
|---|---|---|
| Orbit | `orbit init --non-interactive --machine-name <name> --task-prefix <ABC>` | The task prefix can never be changed |
| Canon | `canon setup` | Writes a skill into provider folders |
| Scribe | `scribe init --provider <p> --target <project>` | Adds hooks to a project's provider settings |
| Formation | `formation init` | Merges hooks into provider settings |

**Adapters stay with Orbit.** Scribe and Canon each ship an Orbit plugin that needs granted permissions. Installing and enabling those is `orbit plugin add` and `orbit plugin enable --grant`, which the house rules reserve for the operator. `tool show` names them as next steps.

### What changed from the first draft

The first draft installed every tool with `npm install --global` and treated npm as the one channel. That is withdrawn. The CLI now installs only signed release binaries into its own directory, and Node is no longer a prerequisite. An npm install is one kind of external install: detected, reported with its version, sufficient for every prerequisite, and never touched.

## Plugins and catalogs

A plugin extends one of the four tools and may come from anyone. The CLI lets a user find one, read what it is and what it asks for, and then decide. The model is Homebrew's taps, with two changes: an entry is data and never a script, and a third-party name never resolves without its catalog.

Today only Orbit can be extended by a third party. An Orbit plugin is a directory, `.orbit-plugin/`, holding a manifest and one program that Orbit runs in a sandbox. Canon, Scribe and Formation have no such extension point, and Canon's design rules out a registry of standards. The catalog format names the target tool so another can be added, and the first release accepts `orbit` only. Packages for an agent host, such as a Claude Code or Codex plugin, are a different thing and are not catalogued.

### What a catalog is

A catalog is a Git repository of plugin descriptions. Fetching it is `git fetch` of data files into `~/.constellation/catalogs/<name>/`. No hook, submodule, build step or script in it is ever run.

```text
acme-plugins/
├── catalog.toml          the catalog's name, owner and contact
└── plugins/
    └── release-notes.toml
```

```toml
# plugins/release-notes.toml
schema = 1
name = "release-notes"
summary = "Draft release notes from merged tasks"
tool = "orbit"
namespace = "release-notes"
author = "Acme Tools"
license = "MIT"
homepage = "https://example.com/acme/release-notes"

[[version]]
version = "1.2.0"
source = "git+https://example.com/acme/release-notes.git"
revision = "4f0c2d19a7b35e8c61d2a9f4b7c3e5d1a8f6b2c4"
digest = "sha256:9b2e7c41d05a8f3366e1b9d7c2a4f08e5b3d6a1c9e7f2b4d8a0c6e3f1b5d7a92c"
builds = false

[version.requires]
orbit = ">=0.55.0 <1.0.0"
platforms = ["linux", "macos"]
programs = ["git"]

[version.permissions]
fs_read = ["{{workspace}}"]
fs_write = ["{{plugin_state}}"]
network = "none"
orbit_tools = ["task.list"]
agent_callable = false
```

`requires` and `permissions` repeat what the plugin's own manifest says, so a search can show them without fetching any code. `author` and `license` are in the entry because Orbit's manifest has no field for them. `namespace` is the name Orbit will know the plugin by. Orbit gives a namespace to the first plugin installed under it on a machine, so two catalogs' plugins with one namespace cannot both be installed, and `plugin show` says so.

`revision` is a full commit id, because a tag can be moved after someone has inspected it. `digest` is required. For a Git source it is the tree digest of the plugin's `.orbit-plugin/` directory at that commit, computed the way a [template's](#snapshots) is. For an archive it is the SHA-256 of the archive's bytes. An entry with a missing field, a missing digest or an unknown field is rejected and reported, never half-read (STD-01 §R29).

### Official and third-party

The official catalog is published by Constellation and is built into the CLI as the catalog named `official`. Every other catalog is third-party, whoever wrote it.

| Rule | Effect |
|---|---|
| A plugin's full name is `<catalog>/<plugin>` | `official/release-notes` and `acme/release-notes` are different plugins and both may exist |
| A bare name resolves only in `official` | `plugin install release-notes` can never install third-party code |
| Output always shows the full name and an origin column | A same-named result is never mistaken for the official one |
| A catalog cannot be named `official`, and the name is the user's to choose at `catalog add` | A third party cannot pick a misleading name for the user |

```text
$ constellation plugin search notes
PLUGIN                  ORIGIN       TOOL   VERSION  COMPATIBLE  SUMMARY
official/release-notes  official     orbit  2.0.1    yes         Release notes from shipped tasks
acme/release-notes      third-party  orbit  1.2.0    yes         Draft release notes from merged tasks
acme/standup-notes      third-party  orbit  0.3.0    no          Daily summary of task movement
```

`COMPATIBLE` compares the entry's range with the installed tool's version. It reads `-` when the tool is absent.

### Where trust is set

Search and inspection trust nothing, because they run nothing. Trust is given at three separate points, each by an explicit act.

| Point | The user decides | Command |
|---|---|---|
| Adding a catalog | That this publisher may describe plugins to me | `constellation catalog add acme <url>` |
| Installing a plugin | That this exact code may be placed on my machine | `constellation plugin install acme/release-notes --digest sha256:<hex> --confirm` |
| Enabling and granting | That it may run, and what it may touch | The tool's own step, such as `orbit plugin enable release-notes --grant fs` |

The catalog is a claim by its publisher. The listed permissions are what the author says the plugin asks for, and the output labels them `requested`. Enforcement belongs to the tool that runs the plugin. In Orbit a manifest's permissions are only a request: nothing runs until the operator enables the plugin with named grants, the sandbox is built from those grants, and an upgrade that asks for more disables the plugin until the operator consents again. The CLI never passes `--enable`, `--grant` or `--allow-build`.

Nothing here proves who wrote a plugin. Orbit checks no signature either. The digest proves only that what was inspected is what gets installed. The one exception is Orbit's own rule for first-party plugins, which it accepts only from the Constellation organisation's repositories.

### What the user sees before choosing

```text
$ constellation plugin show acme/release-notes
PLUGIN       acme/release-notes
ORIGIN       third-party, from catalog acme (https://example.com/acme/plugins.git @ 9c1e7a2)
TOOL         orbit, installed 0.60.0
NAMESPACE    release-notes, free on this machine
VERSION      1.2.0
COMPATIBLE   yes (orbit >=0.55.0 <1.0.0, linux and macos, needs git)
SOURCE       git+https://example.com/acme/release-notes.git @ 4f0c2d19a7b3
DIGEST       sha256:9b2e7c41…a92c
AUTHOR       Acme Tools, MIT
REQUESTED    read the workspace, write its own state, no network, call task.list
BUILDS       no
INSTALL      constellation plugin install acme/release-notes --digest sha256:9b2e7c41…a92c --confirm
THEN         orbit plugin show release-notes, and orbit plugin enable release-notes with the grants you choose
```

Everything above comes from the catalog's data files. `plugin show --source` goes one step further without installing: it fetches the pinned commit with Git into `staging/`, computes the digest, and reads `.orbit-plugin/plugin.yaml` as a file. It reports whether the digest matches, every difference between that manifest and the catalog entry, and any permission the manifest requests that the entry left out. Reading the manifest runs nothing. For the effective sandbox it prints the command `orbit plugin validate <dir> --render`, which Orbit documents as not starting the plugin.

### Installing

`plugin install` needs two things from the user: the digest they inspected, and `--confirm`. Without `--confirm` it prints the record and the steps and installs nothing.

1. Check that the `--digest` given equals the catalog entry's. A catalog changes only on `catalog fetch`, so this fails when the entry has changed since the user looked.
2. Fetch the pinned source into `staging/<catalog>/<plugin>/<version>/`, outside every workspace.
3. Compute the digest of what was fetched. If it differs from the entry, delete the fetch and stop. Nothing has been given to the tool.
4. Refuse a plugin that needs a build step or is incompatible, naming the reason.
5. Hand the verified local directory to the tool: `orbit plugin add <dir>`. The tool installs the bytes that were verified, and never fetches them again.
6. Record the row with the digest and the time it was verified, and print the tool's enable command as the next step.

The plugin is now installed and inert. It can do nothing until the user enables it in Orbit and names its grants. `plugin upgrade` is the same six steps for a newer version, and `plugin uninstall --confirm` runs the tool's own removal and deletes the row.

For a scoped Constellation run, Orbit uses `<root>/orbit` by default, or the `ORBIT_ROOT` supplied inside the scope. The printed follow-up commands set that same root. For example, a run scoped to `/work/team data` prints `ORBIT_ROOT='/work/team data/orbit' orbit plugin show release-notes` and `ORBIT_ROOT='/work/team data/orbit' orbit plugin enable release-notes` (with grants chosen by the user).

The guide skill tells an agent never to pass `--confirm` to `plugin install`. It shows the record and gives the user the command, which also matches the house rule that installing an Orbit plugin is the operator's act.

### How an author makes a plugin discoverable

1. Publish the plugin in a Git repository with the target tool's own manifest. For Orbit that is `.orbit-plugin/plugin.yaml`, checked with `orbit plugin validate`.
2. Publish a catalog. The smallest one is `catalog.toml` and one file under `plugins/`, and it may sit in the plugin's own repository.
3. Give users the catalog's address. They run `constellation catalog add <name> <url>` and the plugin appears in their searches.
4. Optionally, ask to be listed. The official catalog carries a directory of known third-party catalogs: a name, an owner and an address for each. `constellation catalog list --listed` shows them. A listing says the catalog exists. It is not a review of the code, and the user still adds the catalog themselves.

An author checks a catalog before publishing with `constellation catalog add <name> <dir> --dry-run`, which reads a local catalog, reports every entry it would reject, and prints the digest each entry should carry.

### What ships first and what waits

| First | Later, and what would justify it |
|---|---|
| `catalog add`, `list`, `show`, `fetch`, `remove` | Searching inside catalogs the user has not added, from an index built by the official catalog. Justified when the listed directory is long enough that adding one to look is a chore |
| `plugin search`, `show`, `show --source`, `list` | Signed catalogs and signed entries. Justified by the first catalog with more than one maintainer, or a compromised listing |
| `plugin install`, `upgrade`, `uninstall` for Orbit plugins, each verified by digest | Other target tools, when one gains an extension point. Plugins that need a build step |
| The official catalog and the listed directory, as files in one repository | Ratings, download counts and automatic upgrades. Nothing suggests they are needed |

## Status and resumed setup

`constellation status` is the one command an agent needs to know. It writes nothing and works before `init`.

```json
{
  "home": {"path": "/Users/ada/.constellation", "state": "ready", "bin_on_path": true},
  "tools": [
    {"name": "orbit", "state": "ready", "version": "0.60.0", "source": "managed", "verified": "signature"},
    {"name": "scribe", "state": "installed", "version": "0.5.0", "source": "external", "owner": "npm", "verified": null},
    {"name": "canon", "state": "absent", "version": null, "source": null, "owner": null, "verified": null}
  ],
  "hubs": [
    {
      "id": "cws_01JF4T7Q2M8XK3V9B6N5RDWHPA", "name": "workshop", "state": "pending",
      "identified": true, "operational": false, "division": "studio",
      "checks": [
        {"check": "path", "ok": true, "detail": null},
        {"check": "identity", "ok": true, "detail": null},
        {"check": "manifest", "ok": true, "detail": null},
        {"check": "orbit", "ok": false, "detail": "orbit workspace init exited 1: base branch main does not exist"}
      ],
      "nodes": []
    }
  ],
  "next": [
    {"command": "constellation hub init workshop --tool scribe --division studio", "why": "workshop is identified and stopped at orbit"}
  ]
}
```

| Check | Passes when |
|---|---|
| `path` | The registered path exists |
| `identity` | The workspace's `constellation.toml` holds the id the registry has for this path |
| `manifest` | `constellation.toml` parses, and for a Hub it agrees with the registry about its nodes |
| `orbit` | Orbit reports a workspace at this path and the binding names it |
| `tool:<name>` | The tool is installed and its workspace step is counted done, as the [table](#what---tool-does-in-a-workspace) says |
| `dependency` | Every dependency is a workspace this machine knows |
| `template` | Every template the Hub's manifest lists is registered here with the listed digest |

`next` is ordered: what unblocks the most comes first. Orbit, the `PATH` line and each installed tool's own setup come before the workspaces, and the tools a Hub can do without come after them. The human view prints the same payload as short tables followed by the `next` list.

## Repeat runs, failures and collisions

| Situation | Behaviour |
|---|---|
| The same command run twice | The second run reports `unchanged` for each step and exits 0 |
| A step fails part-way | A new reservation stays `pending`; a retry preserves the existing row's state until the final state write, so it may stay `ready`. Completed steps are kept. The error names the step and the command to re-run |
| Re-running after a failure | Steps already true are skipped. The rest run. On success the row is `ready` if it has an Orbit binding, otherwise `pending` |
| Re-running a `pending` command with different flags | The new flag values are applied. Name and path must match the row, or the command is refused |
| Abandoning a failed setup | `hub remove <name> --confirm` drops the row. Files already written stay for the user to delete |
| The name is taken | Refused at step 1, naming the workspace that holds it |
| The path is registered to another workspace | Refused, naming that workspace |
| The id is already registered at another path that still exists | Refused, naming both paths. See [Identity](#identity) for moves and copies |
| `init` targets a directory that is not empty | Refused, pointing at `add` |
| A file `init` would write already exists (only on a re-run) | Identical: skipped. Different: kept and reported as `kept`. Never overwritten |
| A rerun of `init` for the same workspace finds its own `constellation.toml` malformed or holding another workspace's id | Refused with `manifest_invalid` or `id_conflict` before any workspace change; the file, the tree and the registry are left alone |
| A Hub `init` rerun finds its own manifest missing | Registry reconstruction restores members and dependencies, and includes a template entry only when a Hub or member origin pin matches the current registration's digest. A removed or refreshed registration without a matching pin contributes no entry at this phase. The Hub's own template is resolved against the current registration and Create uses its current snapshot. Identify writes its current template entry even if its digest changed and no pin matches, while retaining the Hub's original origin pin. If the Hub's own registered template was removed, `template_unknown` stops the rerun before the manifest is written |
| Two commands at once | The second waits ten seconds for the home directory's lock, then fails with `busy` |
| `registry.db` is lost | `init`, then `hub add` on each Hub. Hub ids, dependencies and tools come back from the manifests, tool ownership from the receipts, and templates from the snapshots. Nodes come back under the rule in the row above: a contained directory that exists is restored by `hub add`, and a pathless node needs `constellation node add <path> --hub <hub>` once its clone's sanitized `origin` (credentials removed, as step 2 defines) matches its `remote` |
| A manifest names a node that is not on this machine | The node is reported as `missing` and not written, whether it has no `path`, a refused one, or a directory that is not there. Nothing is cloned ([what waits](#what-waits)) |
| A download fails its signature or its checksum | The download is deleted and nothing is installed. The version in use is unchanged |
| A new tool version will not start or reports another version | Nothing is published or installed: the staged attempt is removed and the failure is reported. The version in use is unchanged |
| A plugin's fetched bytes do not match its digest | The fetch is deleted. The tool is never called |
| A template snapshot no longer matches its digest | `init` refuses with `template_corrupt` and names `--refresh` |
| A program the CLI calls hangs | It is stopped at its deadline: five minutes for a download, thirty seconds otherwise |

## Walkthroughs

### A fresh machine, guided by an agent

Ada installs the program and asks her agent to set up Constellation. The guide skill loads.

```bash
constellation init
constellation status --json
```

`next` begins with adding `~/.constellation/bin` to `PATH` and `constellation tool install orbit`. The agent shows Ada the line for her shell profile, then installs Orbit. It asks her the two things Orbit's first run needs, a machine name and a task prefix, and warns that the prefix is permanent.

```bash
constellation tool install orbit
orbit init --non-interactive --machine-name ada-laptop --task-prefix WRK
```

The agent asks what the Hub is for and which tools she wants, then creates the Hub and two nodes.

```bash
constellation tool install scribe
constellation hub init workshop --tool scribe --division studio --description "Ada's product workspaces"
constellation node init toolkit --hub workshop
constellation node init lantern --hub workshop --dependency toolkit
constellation status
```

`status` now lists only steps that are hers to approve: reviewing and committing the new trees, `orbit workspace init --mcp` for agent access, and `scribe init --provider claude-code --target ~/workshop`, which adds Scribe's hooks.

### An existing set of repositories and existing tools

Ada already has `~/code/umbrella` with repositories under it, and Orbit installed with npm.

```bash
constellation tool list
constellation hub add ~/code/umbrella --name umbrella --dry-run
constellation hub add ~/code/umbrella --name umbrella
constellation node add ~/code/umbrella/codebases/atlas --hub umbrella
constellation node add ~/code/umbrella/codebases/toolkit --hub umbrella
constellation node update atlas --dependency toolkit
```

`tool list` shows Orbit as `external (npm)`. Nothing is installed over it and every later step uses it. The dry run shows the one file each `add` would add, a `constellation.toml` holding a new id, and that each directory already has an Orbit workspace to adopt. Finding the repositories is the agent's job: it lists the directory and runs `node add` for each one the user confirms. The CLI has no scan.

### Resumed setup

`hub init workshop` stopped at step 5 because the branch Orbit was told to use did not exist. The Hub already has its id. The next day the agent runs `constellation status --json`, reads the failing check in the example above, creates the branch or passes `--branch`, and re-runs the same `hub init`. Steps 1 to 4 report `unchanged`, steps 5 to 7 run, and the row becomes `ready`.

### A second machine, and a lost registry

Ada clones `workshop` and its nodes onto a second machine that has never run the CLI.

```bash
constellation init
constellation hub add ~/workshop
constellation status
```

`hub add` reads the Hub's id and its nodes from `constellation.toml`. `toolkit` and `lantern` sit inside the Hub, so each is matched to its own file and recorded with the same id as on the first machine. A node kept elsewhere has no `path` in the manifest, so `hub add` reports it as `missing`; `constellation node add <path> --hub workshop` restores it once its clone's sanitized `origin` (credentials removed, as step 2 defines) equals the manifest's `remote`. Orbit is bound by path where it knows the workspace. The same three commands restore a machine whose `registry.db` was deleted, except that a node kept elsewhere also needs its `node add` line.

### Two Hubs, a division and a shared dependency

Ada keeps products in `workshop` and research in `fieldnotes`. Both are in the division `studio`. `atlas`, in `fieldnotes`, uses the shared crates in `toolkit`, in `workshop`. A parent Hub, `portfolio`, coordinates both.

```bash
constellation template add studio-hub ~/templates/studio-hub --kind hub
constellation hub init fieldnotes --division studio --template studio-hub
constellation node init atlas --hub fieldnotes --dependency toolkit
constellation hub init portfolio
constellation node add ~/workshop --hub portfolio
constellation node add ~/fieldnotes --hub portfolio
constellation hub list --division studio
constellation node show toolkit
```

```text
$ constellation node show toolkit
NAME         toolkit
ID           cws_01JF4T9C5H2YD7M4Q8Z3KXWNEB
HUB          workshop
PATH         /Users/ada/workshop/codebases/toolkit
ORBIT        ws_toolkit, bound
TEMPLATE     constellation-node  sha256:9a4e21f7…
DEPENDS ON   -
NEEDED BY    lantern (workshop), atlas (fieldnotes)
TOOLS        orbit ready, scribe pending
```

`portfolio` is the root Hub. `workshop` is a Hub and a node at once, under one id. Registering `portfolio` as a node of `workshop` would be refused as a cycle.

## Rust structure and template fit

The code lives in `constellation-works/constellation-cli`, checked out locally as `codebases/constellation-cli`. It starts from `constellation-works/rust-cli-template` with `scripts/init.sh constellation --kind cli`, as the house rule for new CLIs requires. That gives three crates and their enforced direction, and the design adds a fourth.

| Crate | Holds | May use |
|---|---|---|
| `constellation` | The clap tree, output views, error hints, the MCP surface | `cw-cli`, `cw-mcp` |
| `constellation-core` | One app per subject: `home`, `status`, `hub`, `node`, `template`, `tool`, `catalog`, `plugin`. The step lists and every rule, identity recovery included | `cw-app`, `cw-base` |
| `constellation-store` | `registry.db`, the manifest and config readers, the tree digest, the snapshot store and tree writer | `cw-sqlite`, `cw-fs` |
| `constellation-system` (new) | Running other programs: tool probes, `curl`, `git`, `orbit`. Checking signatures and checksums on what they fetched | `cw-supervise`, `cw-git` |

The core defines three traits and the outer crates implement them: a registry, a file tree, and a program runner. Every rule about order, skipping and refusal lives in the core and is tested with fakes.

| Template gives | This CLI uses it as |
|---|---|
| `--root`, `<NAME>_ROOT`, `~/.<name>` | `--root`, `CONSTELLATION_ROOT`, `~/.constellation` |
| One private SQLite file with append-only migrations | `registry.db`. The file name constant changes from `store.db` |
| `--json`, `--format`, one payload per command, exit codes 0, 1, 2 | Unchanged |
| An audit log for mutating commands | Unchanged |
| Every callable leaf command also an MCP tool, with a read-only or mutating flag (deprecated `hub_register`, `node_register` and `template_register` aliases beside `hub_add`, `node_add` and `template_add`; `completions` excepted, with its own `CompletionArgs` and a direct closure in `tools()`; no tool for the root, the grouping nouns, `mcp` or `help`) | Unchanged. The agent can use either surface |
| Goldens for help, output and the MCP tool list | Unchanged |

| Template lacks | What the design adds |
|---|---|
| A config file | A reader for `config.toml` in the store crate, the only crate allowed file access. Unknown keys are load errors |
| Running other programs. Clippy bans it | The fourth crate, using the kit's `cw-supervise` so every child has a deadline and a cleared environment |
| Network access | Still none in the binary. `curl` and `git` do all fetching as child programs, and the binary verifies what they return |
| Signature and digest checks | SHA-256 and one signature scheme, the one Orbit's releases already use, with the release key compiled in |
| A destructive verb | `--confirm` as STD-01 §R5 describes |
| Files embedded in the binary | The two built-in templates and the guide skill, with a test comparing the embedded skill with its source byte for byte (STD-11 §R2) |
| Release and distribution | One native executable per platform on a GitHub release, each with signed build provenance. The npm package carries the SHA-256 of all four, recorded at publication after that provenance is verified, and its installer refuses anything else (STD-05 §R29). The SHA-256 sidecar on the release only detects corruption. The details belong to the [release guide](../../../RELEASING.md), not here |

The fourth crate needs a row in the template's dependency table and its check script. That is the template's stated procedure for a new crate, not a deviation.

Where each part lives in this repository, and how to add a command or a status subject, are in the [build notes](references/build-notes.md).

## Tests

- **The core, with fakes.** Each command's step list runs against an in-memory registry, a fake tree and a fake runner. For every step, one test makes that step fail, re-runs the command, and compares the end state with a clean run.
- **Twice is once.** Every mutating command is run twice in an integration test. The second run must report no change and leave the registry and tree byte-identical.
- **Identity survives.** One test per row of the [identity table](#identity): a clone on a second home directory, a deleted registry, a moved directory, a rename, a change of Hub, a Hub registered as a node, a copied directory, a deleted `constellation.toml`, and two files that disagree. Each asserts the id that results.
- **Identity without Orbit.** With no `orbit` stub on `PATH`, `hub init` refuses and writes nothing, and `hub init --without-orbit` yields an id. Adding the stub and re-running binds Orbit and leaves the id unchanged.
- **The binary, hermetically.** Integration tests run the built program in a temporary home with a `PATH` that holds only stub `orbit`, `curl`, `git`, `scribe`, `canon` and `formation` programs. The stubs record their arguments and serve fixed files, and an environment variable makes one fail.
- **Tool installs are verified.** Tests cover Orbit archives and standalone executables. Altering the checksum list or the asset prevents execution and linking. A binary that reports the wrong version also leaves the previous link in place.
- **External installs are untouched.** With a stub tool placed where npm, Homebrew and cargo put theirs, `install`, `upgrade` and `uninstall` each refuse, and the stub's bytes and time stamp are unchanged.
- **Templates are snapshots.** Registering twice without `--refresh` after the source changed leaves the digest unchanged. Editing a snapshot file makes `init` refuse. Templates holding a setup script, a link that leaves the tree, a `constellation.toml`, and `.orbit/` and `.git/` directories are tested: the script is copied and never run, the link and the `constellation.toml` are each refused, and the two directories are left out and reported.
- **Plugins are verified before the tool sees them.** With a wrong `--digest`, and with fetched bytes that differ from the entry, the `orbit` stub must record no call. With a right one it records exactly one `plugin add` on the staging directory and no `enable`.
- **Catalogs without a network.** Tests build catalogs as local Git repositories, including one with a hook, a submodule and a malformed entry, and assert that nothing in them runs.
- **The public surface.** Help for every command, representative human and JSON output, and the MCP tool list are golden files (STD-01 §R24).
- **Reads write nothing.** `list`, `show`, `search` and `status` run against a read-only home directory, except for explicit source checks that stage Git data temporarily.
- **One real run per release.** A release check installs the real tools in a clean container and runs the fresh-machine walkthrough. It is not part of the pull-request gate because it needs the network.

## Delivery stages

S1 through S4 are complete on the integration branch. The table defines the scope of each stage. Live release verification remains a separate release check.

| Stage | Commands | Done when |
|---|---|---|
| S1 | `init`, `status`, `tool *`, `mcp`, the guide skill | On a clean machine an agent reaches verified tools using only the skill and `status`, and an npm-installed tool is left alone |
| S2 | `hub *`, `template *`, identity, divisions, the manifest | The fresh, existing-workspace and second-machine walkthroughs pass, a Hub is made from a registered template, and an injected failure resumes |
| S3 | `node *`, dependencies, parent Hubs | The two-Hub walkthrough passes, a node is made from a registered template, and both cycle checks refuse |
| S4 | `catalog *`, `plugin *` | A third-party Orbit plugin is found, inspected, verified by digest and installed from a local catalog, with no code run and nothing enabled |

S1 comes first because `hub init` tells the user to run `tool install`, and a command must not be named before it exists. S1 can manage only the tools whose releases are signed by then.

## What waits

| Deferred | Why it can wait |
|---|---|
| Template entries in catalogs, found by search | Registering by address covers a person and a team. Search matters once strangers publish templates |
| A template that runs its own setup | Printing the command keeps third-party code from running at `init`. It can change if that step proves to be forgotten too often |
| Cloning the nodes a manifest names onto a new machine | The private umbrella's bootstrap script does this today. It moves here once the manifest has replaced that script's list |
| Taking a tool away from a workspace | Each tool's removal differs, and two of the four document none |
| Signed catalogs | The digest already fixes what is installed. A signature would fix who published the entry |
| A packaged distribution that carries the four tools and a starter Hub | It needs release engineering for five programs together, and the CLI's surface should settle first |
| Windows | None of the four tools supports it outside WSL2 |
| Reading or changing a tool's own configuration | That is the tool's CLI |

## Operating boundaries

| Subject | Accepted behavior | Operational consequence |
|---|---|---|
| Signed releases | Each of the four tools signs its checksum list with its own key. | A release without a valid signature and matching asset digest cannot be installed. Signing and publishing remain separate operations. |
| Updates | Use `constellation tool upgrade orbit` for a managed Orbit binary. The CLI leaves native updater and scheduler settings alone. | Check the configured executable path before scheduling a managed binary. |
| Multiple checkouts | The local registry maps one Constellation ID to one path. | Move the binding for a moved checkout. Use a new ID for an independent copy. |
| Portable identity | Commit `constellation.toml` with the node to preserve identity across machines. The CLI leaves commits to the user. | A second machine needs the manifest to recover the node’s identity from the repository. |
| Names | A Constellation rename keeps the Orbit binding. | Rename the Orbit workspace separately when needed. |
| ID format | Keep the persisted `cws_` prefix and ULID. Use names in commands for readability. | Changing stored IDs requires a migration. |

## What was checked

The local tests compare clean runs with retries after interruption at the Hub, node, plugin and tool installation steps. They use a temporary registry and fake tools. A separate test registers a subtree of a local bare Git repository, compares its digest with a directory, advances the branch and checks both the changed source and the original pin.

The MCP tool `plugin_show` declares write access because `--source` stages files for inspection. Plugin installation passes verified files to Orbit once, removes its own staging tree and prunes only empty parent directories. An interrupted registry write resumes from the matching Orbit installation.

The following table records the original design inputs from 2026-12-13.

| Claim | Source |
|---|---|
| Each tool's release form, first-run command, own upgrade command and platforms | Each tool's README, install guide and installer: Orbit 0.60.0 on a working branch, Scribe 0.5.0, Canon 0.1.0, Formation 0.4.0 |
| Orbit's releases carry a checksum list and a signature that its installer verifies. Scribe's and Formation's carry SHA-256 checksums | Their installers and install guides |
| Orbit's updater classes an install by its path and replaces only its own directory | Orbit's update source, on the same working branch |
| No tool documents uninstalling its program | A search of the same documents. Absence, not a statement |
| `ws_<name>` ids, `orbit workspace init`, `list`, `rename`, `rebind`, and what `init` writes | Orbit's help fixtures and scoping reference |
| `orbit plugin add` takes a local directory, `enable --grant`, `show`, `validate` | Orbit's help fixtures and plugin design |
| The template's crates, kit, gates and gaps | `rust-cli-template` at template version 57 |
| That repository already has a `template.toml` of its own, a `CLAUDE.md` link to `AGENTS.md` and two tracked files under `.orbit/`, which is why the manifest has another name, inside links are kept and `.orbit/` is left out, not refused | Its tree at commit `2b51a84dd469` |
| Orbit's plugin manifest fields, its grants, its sources and the absence of any registry or signature | Orbit's manifest model and plugin design, on the same working branch |
| No third-party extension point in Canon, Scribe or Formation | Their plugin directories and design documents. For Formation and Scribe this is a search that found none |

The CLI verifies a detached RSA PKCS#1 v1.5 signature over the SHA-256 checksum list with a compiled-in public key. Tests use fixture releases. Live signing, scheduler behavior and publication of the official catalog require separate verification.
