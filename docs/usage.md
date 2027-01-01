---
type: guide
summary: "How to run constellation: setting up the home directory, status, the four tools, plugin catalogs and plugins, output modes, environment variables and exit status."
reader: a person using constellation day to day
question: how do I set up the home directory, run each command, and set its options?
created_date: 2026-11-22
updated_date: 2026-12-30
---

# Using constellation

This page tells a person using `constellation` day to day how to set up the
home directory and run each command, and lists the settings each one takes.
Run `constellation --help` for the single flat list of commands and the
global flags, or add `--help` after a command for its arguments and examples.

## Contents

- [The home directory](#the-home-directory)
- [Status](#status)
- [Tools](#tools)
  - [Which install a command acts on](#which-install-a-command-acts-on)
  - [Install and upgrade](#install-and-upgrade)
  - [Retained versions and reinstall](#retained-versions-and-reinstall)
  - [Uninstall](#uninstall)
  - [Resume an unfinished uninstall](#resume-an-unfinished-uninstall)
- [Shell completions](#shell-completions)
- [Hubs, nodes and templates](#hubs-nodes-and-templates)
- [Plugins and catalogs](#plugins-and-catalogs)
- [MCP server](#mcp-server)
- [Configuration](#configuration)
- [Audit log](#audit-log)
- [Troubleshooting](#troubleshooting)

```sh
constellation init
constellation status --json
```

## The home directory

`init` creates the home directory (`--root`, else `CONSTELLATION_ROOT`, else
`~/.constellation`). It makes `registry.db`, `config.toml`, `bin/`, `tools/`,
`templates/`, `catalogs/`, `staging/` and `completions/` there, with
`constellation`'s own `zsh`, `bash` and `fish` completion scripts in the last
one. It also writes the guide skill in `skills/constellation-guide/`.

A relative directory is read against the one the command started in, and every
report shows the absolute path. A directory reached through a symbolic link of
yours, or with `..` in its path, is refused by the first command that writes.

Each step reports `created`, `unchanged`, `replaced`, `migrated`, `kept` or
`skipped`. `replaced` covers the guide and `constellation`'s completion
scripts when they differ from this binary's copy. `migrated` covers the
registry when its older format is brought to this binary's format. `kept`
means something is left alone, such as an edited `config.toml`.

A second run leaves the setup files and registry records unchanged and
reports completed steps `unchanged`. Extra guide entries remain in place. A
listable extra entry gets its own `kept` step only when it does not obstruct a
shipped file.

A file or link at a directory prefix of shipped files, such as
`references`, has no separate extra-entry step; each blocked shipped file gets
a `kept` step whose detail names the obstruction. A scoped run without
`--skill-dir` reports its guide link `skipped`.

It still appends a start and an outcome for that `init` to the audit log,
`audit.jsonl` (see [Audit log](#audit-log)). A successful `--dry-run` reports
the steps and writes nothing, not even an audit entry.

What that read does depends on the registry, not only on whether the sidecars
are missing:

| Registry | `init --dry-run` |
|---|---|
| Zero-byte `registry.db`, no nonempty `registry.db-wal` | Empty store. Prints a plan and writes nothing, even with both sidecars absent |
| Nonempty `registry.db-wal` beside a file shorter than two bytes | Damage, so `store_corrupt`, and no plan |
| Healthy `registry.db` missing `registry.db-wal` or `registry.db-shm` | `store_wal_unavailable`, and no plan |
| Both sidecars exist, but the log cannot be read without recovery | `store_wal_unavailable`, and no plan. The main file is not served |
| Damaged `registry.db` with a sidecar missing and no `registry.db-journal` beside it | `store_corrupt` and no plan when the file is not a database or `registry.db-wal` is absent or empty; `store_wal_unavailable` and no plan for other damage with content in `registry.db-wal`. Do not delete `registry.db` without a yes |
| Damaged `registry.db` with a sidecar missing, and a `registry.db-journal` beside it | `store_wal_unavailable`, and no plan. The journal may restore the file, so the damage check does not run |

The damage check runs only when a sidecar is missing, and a
`registry.db-journal` beside the registry skips it.

Check for `registry.db-journal` first and leave it intact. Without a rollback
journal, or with clean journal residue (such as a zero-header journal left by
a committed SQLite `PERSIST`-mode transaction), run an ordinary same-home
`init` to restore the missing sidecars.

Without a journal, a failed `init` on a damaged `registry.db` with both
sidecars absent reports `store_corrupt` and writes the audit log; if the file
is still a database (for example, a damaged schema page), it can also create
`registry.db-wal` and `registry.db-shm`.

With a hot `registry.db-journal`, recover it before retrying `init`. Normal
`init` reads first and stops with `store_sqlite_error` before its write can
recover the journal (see [Configuration](#configuration)).

Both sidecars can exist while the log still cannot be read without recovery:
its index does not match the log, or a sidecar cannot be read. Make an
unreadable sidecar owner-readable again. An ordinary same-home `init` is a
write. It restores missing sidecars and rebuilds a log it can open.

`init` never edits a shell profile: it prints the `export PATH=...`
line that puts `bin/` on `PATH`.

Paths in suggested commands are quoted for a POSIX shell and retain their
original bytes on Unix. If a path cannot be represented (for example, a NUL
byte, a non-UTF-8 path off Unix, or the platform `PATH` separator in a
`PATH` line), a shell command suggestion reports the path and fails before
running the intended command, and a prose follow-up reports the path
separately.

A `template add --refresh` suggestion uses the absolute source
path stored in the registry. `template add` resolves relative directory
sources against the working directory and returns `template_source_not_utf8`
before registering anything if the resulting path is not UTF-8.

`init` deletes nothing under the guide skill's directory, and no step reports
`removed`. A file, folder or link this binary does not ship is left in place,
whether you added it or an older version wrote it; when its name can be
listed, it gets its own `kept` step only when it does not obstruct a shipped
file. A file or link at a directory prefix of shipped files, such as
`references`, stays in place without its own extra-entry step; each shipped
file it blocks is instead reported `kept`, with the obstruction named in its
detail. A shipped guide file that differs from the binary's copy is
`replaced` instead. Before
replacing it, `init` saves its previous bytes as
`skills/constellation-guide.saved/<file>.<sha256>`, and the step's detail
names that copy. `init` never removes saved copies.

The guide is linked into each agent's skills folder that exists:
`~/.claude/skills/` (`CLAUDE_CONFIG_DIR`) and, when `~/.codex` exists
(`CODEX_HOME`), `~/.agents/skills/`. A folder entry that is not this CLI's
link is left alone and reported. Under `--root` or `CONSTELLATION_ROOT` no
link is made outside the home unless `--skill-dir <DIR>` names where, and
`config.toml`'s `[skill] link = false` turns linking off.

### Rare cases: a guide entry is kept instead

A folder with no shipped file inside it gets one `kept` step for the whole
folder, not one per entry. A name that is not UTF-8 is left in place but
gets no step at all. A file or link at a directory prefix of a shipped path,
such as `references`, stays in place without an extra-entry step; each shipped
file it blocks is instead `kept`, with the obstruction named in its detail.

A shipped file is instead `kept`, with the reason, when it cannot be read
(for example, a file open to other users or over 1 MiB), when something is
in its way at the file itself or at its saved copy, when that saved copy
already holds different bytes, or when an existing saved copy cannot be
verified as holding the same bytes — for example, a regular saved copy
whose bytes in fact match but that is unreadable to the store, such as one
with mode 0644. In each `kept` case the shipped file is left alone.

Resolve a `kept` case before retrying, according to its reason. When an
entry obstructs the shipped file or its saved copy, move that entry aside
and run `init` again with the same scope. A filesystem error while
creating the saved copy is different, and no entry need be in the way: the
digest-named saved copy may be absent. `init` then aborts with that error
instead of reporting `kept`, and it leaves the existing shipped file
intact, because it replaces the file only after the previous bytes are
saved; `status` keeps reporting that the guide differs. Check the reported
error, correct what prevents the saved copy from being written, and run
`init` again with the same scope. The retry preserves the edited guide: it
saves those previous bytes before replacing the file.

## Status

`status` writes nothing and works before `init`. It reports the home
directory, the four tools, and `next`: the commands to run, what unblocks
the most first.

```sh
constellation status
constellation status --json
```

## Tools

```sh
constellation tool list
constellation tool show orbit
constellation tool install orbit
constellation tool upgrade --all
constellation tool uninstall orbit --confirm
```

A tool is `absent`, `installed` (its program runs) or `ready` (its own
first-run setup is done). `SOURCE` is `managed` for a binary this CLI
installed under `tools/<tool>/<version>/` whose `receipt.json` matches it,
or `external (<owner>)` for one npm, Homebrew, cargo or an installer put on
`PATH`. The CLI never changes an external install.

The rest of this section describes the lifecycle of a managed tool: Orbit,
Canon, Scribe and Formation. `tool install`, `tool upgrade` and
`tool uninstall` each take `--dry-run`, which previews without changes.

### Which install a command acts on

`tool install` and a named `tool upgrade` check what is on the machine before
they look up a release:

| Found | Outcome | Next step |
|---|---|---|
| A managed install whose binary no longer matches its receipt, or whose receipt is unusable | `tool_altered`, even if an external install is also present | Run `tool uninstall <tool> --confirm`, inspect what it keeps, then install again |
| Only an external install | `tool_external`, with the owner's command. Nothing is downloaded, and a version directory left under `tools/` is not used | Use the owner's command. To switch to a managed install, remove the external one that way, then run `tool install <tool>` |
| A managed install, alone or beside an external one | The command acts on the managed install only | `status` says which one runs |
| Neither | `install` goes on. `upgrade` returns `tool_not_installed` | Run `tool install <tool>` |

`upgrade --all` lists each external-only tool with its owner's command and
skips it. `uninstall` checks first whether another installed tool depends on
the target and can return `tool_needed`. When no dependent blocks it, a pure
external install returns `tool_external` with the owner's removal command.

### Install and upgrade

`install` takes `--version <v>`, else the latest release. `upgrade` moves a
managed tool to a newer latest release and never to an older one. If the
selected version is already linked, its version stays unchanged and its
record and completion scripts are brought up to date. A version directory
that matches its receipt is linked without a download (see
[Retained versions and reinstall](#retained-versions-and-reinstall)).
Otherwise the version is staged and then activated.

Each attempt uses a fresh private `tools/<tool>/.incoming-<id>/` directory.
The CLI downloads the platform asset, checksum list and signature with
`curl`. It verifies the list with the tool's compiled-in release key and
checks the asset's SHA-256. It unpacks Orbit or writes the standalone
executable in that directory, runs `--version` there and writes a receipt
covering the entire payload. It renames the completed directory to
`tools/<tool>/<version>/` and only then points `bin/<tool>` at it, which
activates the version.

| Where it fails | What you have | Safe retry |
|---|---|---|
| Before the link switch: release lookup, download, checksum, signature, unpacking, version check, receipt or publication | The previous version, if any, stays active | Clear the cause and rerun the same command. A version already published is linked without another download |
| After the link switch: recording the installation, pruning old versions or writing completion scripts | The error is reported and the new version stays active | Clear the cause and rerun `tool upgrade <tool>`, which may report the version unchanged or move to a newer release. To stay on the active version, run `tool install <tool> --version <active>` |

`upgrade` prints the tool's follow-up commands without running them.
`upgrade --all` prints its plan and applies it only with `--confirm`. The plan
also reports when confirming would rewrite completion scripts at the same
version.

### Retained versions and reinstall

An `install` or `upgrade` that switches versions keeps the one linked
before. It prunes any other version only when its complete receipt matches.
The CLI lists leftover attempts and superseded versions it could not verify
as `kept` paths. In JSON and MCP,
`kept` is an array of paths on the install result and each upgrade item.
Review them before removing anything. An abandoned download can stay where
it is, because a new attempt uses a different directory.

| `install --version <v>` selects | Outcome |
|---|---|
| A retained version whose directory matches its receipt | Links it again without a download. A rollback changes the binary only: if the newer version migrated the tool's data, follow the tool's own guidance |
| A retained version whose directory does not match | `path_occupied`, and nothing is installed. Inspect the named directory and move it aside yourself before retrying |
| A different version with no directory yet | Installs into its own directory. The version linked before stays in place for rollback, without being checked or listed under `kept`. Any other superseded version directory that cannot be verified stays in place and is listed under `kept` |

The checks under
[Which install a command acts on](#which-install-a-command-acts-on) come
first, so with only an external install every version returns
`tool_external`. Older binary-only receipts still support rollback but cannot
authorize automatic pruning.

### Uninstall

`uninstall` needs `--confirm` and never deletes a tool's own data directory.
After the dependency check, it removes the tool's completion scripts, writes
a version marker, removes the managed link, removes the version directories
it can verify, deletes the registry row and clears the marker.

It removes a version directory only when the complete receipt matches the
binary and the entire payload. An older binary-only receipt, an extra file,
a link or an unreadable entry leaves the whole version in place. Other files
and abandoned attempts also stay. The CLI lists these paths under `KEPT`
(`kept` in JSON and MCP). If it cannot list a directory or represent a name,
it reports the parent directory. The managed command, completion scripts and
registry row are removed even when files stay. Inspect retained files before
moving them aside if they block a reinstall.

### Resume an unfinished uninstall

When a confirmed uninstall fails, clear the cause and run
`tool uninstall <tool> --confirm` again:

| What failed | What you have | What the retry does |
|---|---|---|
| On the first attempt, removing a completion script or the managed link | The tool is still linked | Runs the whole uninstall |
| Removing a version directory or the registry row | The link is gone and the marker remains | Resumes from the marker, even if the registry row is missing or names another version |
| Clearing the marker | The link and row are gone | Clears the marker |

Every retry checks each remaining version again and leaves a replacement
external link alone. A partly removed version that no longer matches its
receipt is kept. Neither the marker nor a registry row proves ownership of
files. If both the link and the tool's directory are already gone but the row
remains, retrying removes the leftover completion scripts and row.

You can install the tool again instead. When the install has to fetch the
version, how far it gets decides whether the uninstall can still be resumed:

| Install attempt | Marker | Safe retry |
|---|---|---|
| Fails at release lookup, download, checksum or signature | Stays | Rerun the install, or rerun `uninstall --confirm` to finish the removal |
| Fails later: unpacking, version check, receipt, publication or the link switch | Already cleared. `uninstall --confirm` now removes nothing: it lists the tool's directory under `KEPT`, or returns `tool_external` if an external install is on `PATH` | Rerun the install. Once it succeeds, uninstall again if you still want the tool removed |

An install that reuses a version directory clears the marker only after it
switches the link, before it records the version.

## Shell completions

```sh
constellation completions zsh
constellation completions bash
constellation completions fish
```

`constellation completions <shell>` prints the completion script for
`constellation`'s commands to stdout. The script is always the raw script,
verbatim, in every output format: `--json` and `--format json` change
nothing, so loading or redirecting the output works exactly as it does
without them. (The MCP `completions` tool differs; see
[MCP server](#mcp-server).) `init` writes `constellation`'s own
`zsh`, `bash` and `fish` scripts under `~/.constellation/completions/` (or
`$CONSTELLATION_ROOT/completions/`). Installing or upgrading a managed tool
(`orbit`, `canon`, `scribe`, `formation`) runs `<tool> completions <shell>`
and writes its scripts there too (`zsh/_<tool>`, `bash/<tool>.bash`,
`fish/<tool>.fish`), replacing previous scripts so they match the installed
binary; uninstalling removes that tool's scripts. A tool version without a
`completions` command is skipped and reported with a warning without failing
the install.

`constellation` never edits shell startup files. Add one line once to load
scripts for `constellation` and every installed tool:

- **zsh** (`~/.zshrc`, before `autoload -Uz compinit && compinit`):

  ```zsh
  fpath=(~/.constellation/completions/zsh $fpath)
  ```

- **bash** (`~/.bashrc`):

  ```sh
  for f in ~/.constellation/completions/bash/*.bash; do [ -r "$f" ] && source "$f"; done
  ```

- **fish** (`~/.config/fish/config.fish`):

  ```fish
  for f in ~/.constellation/completions/fish/*.fish; source $f; end
  ```

The command line's behaviour is the cw-kit's (`cw-cli`), shared by every
Constellation CLI. `--format` picks how a result is written: `table`, `json`
(one JSON document, also `--json`), or `auto`, a table on a terminal and
tab-separated lines in a pipe. A command writes only its result to stdout;
notices, warnings and errors go to stderr. A failure is an `error:` line,
followed by a `hint:` line when there is a known fix. With `--json`, a
result is one JSON document on one line of stdout, and a failure is one
object on stderr: `{"error": ..., "code": ..., "hint": ...}`, with `hint`
`null` when there is none. `completions` is the exception: it is not a
structured result, and it prints the raw shell script verbatim in every
format, `--json` included, so there is no JSON document to parse from it.
An ESC or other terminal control character in
stored text is shown as an escape (`\u{1b}`), never sent to the terminal
raw.

`status` and list commands report each invalid registry row as a warning,
with its table, key and cause. Valid rows remain visible, but the listing is
incomplete until the damaged records are repaired. Warnings go to stderr in
all CLI formats; MCP returns them in the result's `warnings` array.

## Hubs, nodes and templates

Git addresses supplied for remotes, catalogs and templates must not embed HTTP credentials or SSH passwords. Use a Git credential helper or SSH agent. Credentials in discovered Git origin URLs are removed before a remote is recorded.
A catalog added before this check with credentials in its address is refused by `catalog fetch` (named, bulk or `--dry-run`) without fetching or changing it; remove it and add it again without them.


A Hub is a Git repository that coordinates others: its `constellation.toml`
lists its nodes, and its `INDEX.md` shows them. A node is a repository in a
Hub, by default under `<hub>/codebases/<name>`. Both need Orbit installed and
set up (`orbit init`), unless `--without-orbit` is given.

```sh
constellation tool install orbit
constellation hub init workshop
constellation node init toolkit --hub workshop
constellation node init lantern --hub workshop --dependency toolkit
constellation hub show workshop
constellation node add ~/workshop/codebases/toolkit --hub workshop
constellation template add studio-hub ~/templates/studio-hub --kind hub
constellation hub init studio --template studio-hub
```

`--tool` names a tool the Hub or node uses besides Orbit. `--tool`,
`--dependency` and `--label` can each be given more than once. The manifest
that `--help` names as a default is the workspace's own
`constellation.toml`, and the config is the `[defaults]` table of the home
directory's `config.toml`: `tools`, `hub_template`, `node_template` and
`branch`. `node init` without `--hub` takes the Hub that holds the
current directory, and `node add` the one that holds the current
directory or the path it is given.

Use `hub add` and `node add` for existing directories and `template add`
for a template source. For one release, the old `register` commands still
work and print a migration warning on stderr. MCP clients can switch from
`hub_register`, `node_register` and `template_register` to `hub_add`,
`node_add` and `template_add` with the same arguments. The old tools return
a migration notice in `warnings`. The workspace JSON `action` value for
an adoption stays `register`.

For Hubs and nodes, `init` and `add` run the same seven steps: check, reserve the id in
the registry, create the tree (`init` only: `git init` and the template's
files, never over an existing file), reconcile `constellation.toml` and,
for a node, its entry in the Hub's `constellation.toml` manifest, sync the
Hub's generated `INDEX.md` block when present, bind Orbit (`orbit workspace
init`, or adopt Orbit's workspace at the path), record the tools, and set
the state according to the binding. Hub `init` creates `INDEX.md` when it is
missing. Node `init` and `add`, and Hub `add`, leave a missing index absent; every form
leaves an existing index without generated markers alone. Node entries go
in the Hub manifest, while the index reflects them only when its generated
block is present. When node registrations overlap in the same registry,
each locks the Hub, rereads its manifest and merges its entry before
syncing the index and releasing the lock.

Hub `add` also restores eligible existing node directories listed
in its manifest, adopting an Orbit workspace already at each path without
creating one when none exists. Nothing is committed. Checks can refuse setup
before reservation (for example, when a registration path is missing), so no
new registry row or id is reserved in that case. After a new workspace is
reserved, a failure before the final state update leaves its row `pending`
with its id. On a retry, reservation preserves an existing row's state, so
an interrupted retry can leave it `pending` or `ready`. Once the underlying
failure is fixed, rerunning the command resumes setup. Successful setup marks
the workspace `ready` when it has an Orbit binding; without a binding, it
remains `pending` until a later setup binds it. For example, a new workspace
set up with `--without-orbit` is `pending`. A rerun of `init` for the same
workspace refuses to proceed when its own
`constellation.toml` is malformed (`manifest_invalid`) or holds another
workspace's id (`id_conflict`). Both refusals preserve the workspace manifest,
tree and registry rows. An ordinary run without `--dry-run` can still append
the audit start and failure outcome. An id that is not `cws_` followed by a
26-character ULID makes the file `manifest_invalid`: the id is refused as the
file is read, before it is compared with the registry. A well-formed id that
differs from the registry's is `id_conflict`. For `manifest_invalid`, use the
diagnostic's path and details to open the manifest and identify the malformed
field; a Hub manifest can contain several IDs. If `[workspace].id` is
malformed, confirm the Hub or node's own id against its row in `hub list --json`
or `node list --json`, then
change only that field back. If a Hub's `[[node]].id` is malformed, use that
member's node row; if a `[[node]].depends_on[].id` is malformed, use the row for
the referenced workspace. Run those lookups in the same Constellation registry
as the failed command: pass the same `--root <DIR>`, keep the same
`CONSTELLATION_ROOT`, or use the same default root when neither was set. Do not
replace a member or dependency id with the Hub's `[workspace].id`. Leave the
rest of the file as it is. Otherwise, restore a valid manifest or fix its TOML
syntax and supported schema. For `id_conflict`,
compare the reported id with the registry id and, after confirming this is the
intended workspace, change only the manifest's id to the registry id. Then run
the command again. A Hub `init` rerun whose own manifest is missing rebuilds
registered members and their dependencies from the registry. During that
reconstruction, a template entry is restored only when a Hub or member's
origin pin matches the current registration's digest; a removed or refreshed
registration with no matching pin contributes no entry at this phase. The
rerun resolves the Hub's own template against the current registration and
uses its current snapshot in Create. Identify then writes that registration's
template entry, even if its digest changed and no workspace pin matches it;
the Hub's origin pin retains its original digest. If the Hub's own registered
template was removed, resolution fails with `template_unknown` before the
missing manifest is written. `--dry-run` lists every file and step and writes
nothing.

Every workspace has a permanent id (`cws_…`) in its own `constellation.toml`.
`add` reads it from there, then from the Hub's manifest, then from the
registry, and mints one only when none is found, so a fresh clone or a new
home keeps the same id. In the manifest, a node is matched to a directory by
its `path` when that path resolves inside the Hub to the directory, and
otherwise by its Git remote. A node with no `path` can be matched by remote
only. A node whose `path` is refused (absolute, containing `..`, itself a
link, or resolving outside the Hub or to the Hub itself) is not matched at
all, by path or by remote.

`hub add` also registers a listed node, but only when its `path`
resolves inside the Hub to a directory on this machine. A node with no
`path` is left for `node add <path> --hub <hub>`, which matches it by
remote. A node with a refused `path` is not registered and gets no id from
the manifest. A copied directory with the same id is refused until
`--new-id` gives it one of its own. The workspace's own file wins over
flags: `add` refuses a flag that disagrees with it. The exception is
`--name` under `--new-id`, which may give the copy a name that differs from
the copied file's. A conflicting description or label is still refused; a
label conflicts when the copied file holds its key with another value.
Omit the conflicting flag to adopt the manifest's value, or use the
suggested `update` command to change a workspace already registered in
that role. Recovery commands carry the selected `--root` when the run was
scoped by `--root` or `CONSTELLATION_ROOT`.
`--division` is a Hub-only `add` flag: `hub add` takes it, and
`node add` refuses it as a usage error.

A node's dependencies and a Hub registered as a node of another Hub
(a parent Hub) are checked for cycles. During Hub registration, a manifest
dependency that would create a cycle is left out of the registry and reported
in the node's detail. The node can still be registered. `remove --confirm` forgets the
registry rows and the Hub's manifest entry; the files, `constellation.toml`
and Orbit's workspace stay, so `add` restores the same id.

A template is a tree `init` copies. `constellation-hub` and
`constellation-node` are built in. `template add <name> <dir>` or
`git+<url>[#<reference>]` reads the source once into a read-only snapshot
under `templates/sha256-<hex>/`, named by its SHA-256 digest of the tree; a
Git reference is pinned to a full commit. `--subdir` names the directory
inside the source that is the template, and `--kind` says what the template
makes when its own manifest does not.

`.git/` and `.orbit/` are left out and reported; a `constellation.toml` or a
link leaving the tree is refused. Each use checks the snapshot against its
digest. A mismatch gives `template_corrupt`. Use `template add --refresh`
to take a new snapshot.

`template list` and `template show` compare local directories by digest.
For Git, run `constellation template show <name> --check-source` to fetch
the source and compare it with the snapshot. This leaves the snapshot
unchanged. If the saved Git address contains embedded credentials, the
check returns `template_source_invalid` before staging or fetching anything.
Use a Git credential helper or SSH agent and register a clean address under
a new name.

Nothing in a template runs: its `constellation-template.toml` may list `next`
commands, which `init` prints. A description or branch (`{{description}}` or
`{{branch}}`) goes into one as a literal shell word, so write its placeholder
unquoted; where that cannot be done safely the placeholder stays and the step's
`why` gives the value.

`status` lists every Hub with its nodes and their checks: the path exists,
the id in `constellation.toml` matches, the template snapshot is intact,
Orbit's workspace is bound at the path, each tool's step is done, and each
dependency is known.

## Plugins and catalogs

```sh
constellation catalog fetch official
constellation catalog add acme https://example.com/acme/plugins.git
constellation plugin search notes
constellation plugin show acme/release-notes
constellation plugin show acme/release-notes --source
constellation plugin install acme/release-notes
constellation plugin list
```

A catalog is a Git repository of plugin descriptions: `catalog.toml`, one
`plugins/<name>.toml` per plugin, and for the official catalog a
`listed.toml` of known third-party catalogs (`catalog list --listed`; a
listing whose address `catalog add` would refuse gets a `problem` and an empty
`command`). It
is fetched with Git as data into an object store under `catalogs/<name>/`
and read from the objects: nothing is checked out, and no hook, submodule,
filter or script in it runs. A catalog changes only on `catalog add` and
`catalog fetch`. An entry with a missing or unknown field is rejected and
reported, never half-read. `catalog add <name> <url-or-path> --dry-run`
checks a catalog before it is published and prints the digest each version
should carry.

The catalog named `official` is built in and fetched from
`https://github.com/constellation-works/plugins`; no other catalog may take
that name. A plugin's full name is `<catalog>/<plugin>`, and a bare name
resolves only in `official`. `search`, `show` and `list` read only what was
fetched. `show --source` fetches the pinned commit into
`staging/<catalog>/<plugin>/<version>/`, computes the digest of its
`.orbit-plugin/` and compares its manifest with the entry.

`plugin install` without `--confirm` prints the record and the six steps.
With `--digest sha256:<hex> --confirm` it checks the digest given against
the entry, fetches the pinned commit into `staging/`, refuses a fetch whose
digest differs, a build step or an incompatible version, hands the verified
directory to `orbit plugin add`, and records it. It never passes
`--enable`, `--grant` or `--allow-build`: the plugin stays disabled until
you enable it in Orbit with the grants you choose. `plugin upgrade` runs the
same steps through `orbit plugin upgrade`, and `plugin uninstall --confirm`
runs `orbit plugin remove` and deletes the record. Catalog removal waits for
an in-flight confirmed plugin install or upgrade to finish; it refuses while
any plugin from that catalog is recorded. Concurrent operations can time out
while waiting for the handoff lock.

With `--root` or `CONSTELLATION_ROOT`, plugin operations use `<root>/orbit`
as Orbit's root unless `ORBIT_ROOT` names a directory inside that scope. The
printed show and enable commands set `ORBIT_ROOT` to the same directory; use
that root for later Orbit operations too. For example, after installing under
`--root '/work/team data'`, run
`ORBIT_ROOT='/work/team data/orbit' orbit plugin show release-notes`.

## MCP server

`constellation mcp` serves the leaf commands as Model Context Protocol
tools on stdin and stdout, for an agent's MCP client, until the client
closes its input. A leaf command is one with no subcommands: `init`,
`status` and `completions`, and every verb of `hub`, `node`, `template`,
`tool`, `catalog` and `plugin`. The root command, those grouping nouns on
their own, `mcp` itself and the generated `help` have no tool:

```sh
constellation --root <DIR> mcp
```

Each tool is named after its command, with `_` between the words
(`status`, `tool_install`), takes the command's arguments as JSON fields, and returns what
the command prints with `--json`. The `init` tool applies by default; call
`init` with `dry_run: true` to request a read-only plan. Beside `hub_add`, `node_add` and
`template_add` sit the deprecated `hub_register`, `node_register` and
`template_register` aliases, with the same arguments; each returns a
migration notice in `warnings`. The one different shape is `completions`:
the command line prints the raw script even with `--json`, while the tool
returns a JSON object whose `script` field holds that same script. When a successful call has warnings (an
audit line that could not be written, or unreadable store records skipped on
a read), the tool result carries them in a `warnings` field. A failure is a
tool error carrying the same `code` the command line reports. A change made
through a tool is audited with the surface `mcp` and the client's name as
the actor.

## Configuration

Every variable the CLI reads, generated from their declarations (the
kit's, then the CLI's own); `make goldens UPDATE=1` rewrites it:

<!-- generated: environment table -->
| Variable | Meaning | Default | Flag |
|---|---|---|---|
| `CONSTELLATION_ROOT` | The data directory. | `$HOME/.<app>` | `--root` |
| `CONSTELLATION_FORMAT` | The output format. | — | — |
| `CONSTELLATION_LOG` | The log filter. | — | — |
| `NO_COLOR` | Any non-empty value turns color off. | — | — |
| `CLICOLOR_FORCE` | Any non-empty value turns color on for a terminal, even a `dumb` one; `NO_COLOR` still wins. | — | — |
| `TERM` | The terminal type, such as `dumb`. | — | — |
| `COLUMNS` | The width in columns that a table must fit, when it is a positive number. | — | — |
| `HOME` | The home directory; the default data directory is under it. | — | — |
| `USER` | The user the environment claims, recorded as the self-reported actor; a claim, not an identity. | — | — |
| `USERNAME` | The claimed user when the one above is unset, empty or not UTF-8, on every platform. | — | — |
| `PATH` | Where tools are looked up; every program the CLI runs gets it. | — | — |
| `PWD` | The directory relative paths are read against; set from the process at start. | — | — |
| `ORBIT_ROOT` | Orbit's home directory, read to tell whether Orbit is set up. | ~/.orbit | — |
| `CANON_ROOT` | Canon's home directory, read to tell whether Canon is set up. | ~/.canon | — |
| `SCRIBE_ROOT` | Scribe's home directory, read to tell whether Scribe is set up. | ~/.scribe | — |
| `FORMATION_HOME` | Formation's home directory, read to tell whether Formation is set up. | ~/.formation | — |
| `CLAUDE_CONFIG_DIR` | Claude Code's folder; init links the guide skill into its skills/. | ~/.claude | — |
| `CODEX_HOME` | Codex's folder; when it exists, init links the guide into ~/.agents/skills/. | ~/.codex | — |
<!-- end generated -->

Unset, the output format is `auto` (`--format auto|table|json`, `--json`),
logging is at `warn` (try `debug`), color is on for a terminal, tables fit
the terminal's width (`COLUMNS`, else the size the terminal reports), and
the audit log records no actor. A `CONSTELLATION_LOG` that does not parse is
reported once as a warning and logging stays at `warn`.

The environment is read once at start. An empty variable counts as unset
(`CONSTELLATION_LOG=` logs at `warn`).

Records live in a SQLite database, `registry.db`, under the home directory,
with SQLite's `registry.db-wal` and `registry.db-shm` beside it. A mutating
command appends a start and outcome to the audit log,
`audit.jsonl`; `.audit.lock` is its lock file. Every file is `0600` and the
directory `0700` on Unix.

Reading commands (`status`, `tool list`, `tool show`,
`init --dry-run` and their MCP tools) create, rebuild and change no file
(STD-01 R31): not the audit log, not `registry.db-wal` or `registry.db-shm`, and
not their contents or modification times, in a directory you can write and
in one you cannot.

A write keeps `registry.db-wal` and `registry.db-shm` after it
ends, so a store this CLI wrote is readable. A strict read tells these
registries apart, and it creates or changes no file in any of them:

| Registry | Strict read |
|---|---|
| Zero-byte `registry.db`, no nonempty `registry.db-wal` | Empty store. A missing sidecar does not stop it. `init --dry-run` prints a plan |
| Nonempty `registry.db-wal` beside a file shorter than two bytes | `store_corrupt`. The log holds data the main file lost |
| Healthy registry missing `registry.db-wal` or `registry.db-shm` | `store_wal_unavailable`. The main file alone is not trusted |
| Both sidecars exist, but the log cannot be used as it is | `store_wal_unavailable`. The main file is not served in place of the log |
| Damaged `registry.db`, or a file that is not a database, with a sidecar missing and no `registry.db-journal` | `store_corrupt` when the file is not a database or `registry.db-wal` is absent or empty (including when both sidecars are absent); `store_wal_unavailable` for other damage with content in `registry.db-wal` |
| Damaged `registry.db` with a sidecar missing and a `registry.db-journal` beside it | `store_wal_unavailable`. The journal may restore the file, so the damage check does not run |

A missing sidecar is a copy of `registry.db` alone, or one file a tool
removed, including when a `registry.db-journal` is also present. A writer may
exist, and the main file alone may lack committed records. The read does not
read around the sidecars, does not touch any `registry.db-journal`, and does
not create the sidecars.

The error hints to leave any `registry.db-journal` intact and, when no hot
journal is present, run `constellation init` with the same home.

The log cannot be used as it is when its index needs recovery, or when a
sidecar cannot be read. Nothing is created. Make an unreadable sidecar
owner-readable. An ordinary `constellation init` with the same home is a
write; it restores missing sidecars and rebuilds a log it can open.

Do not delete a damaged `registry.db` without a yes.

When the code is `store_wal_unavailable`, or a hot journal is present, check
whether `registry.db-journal` sits beside `registry.db` and leave it intact:

- **No `registry.db-journal`, or clean journal residue:** when no journal is
  present, or only clean residue remains (such as a zero-header journal left
  by a committed SQLite `PERSIST`-mode transaction), run an ordinary same-home
  `constellation init` (with the same `--root`, `CONSTELLATION_ROOT` or
  default `~/.constellation`) to restore `registry.db-wal` and
  `registry.db-shm` via its read-before-write check and write transaction;
  other writing commands may call the strict read first and refuse with
  `store_wal_unavailable`. Then retry the read.
- **Hot `registry.db-journal` present (unfinished rollback transaction):**
  journal recovery is a prerequisite before retrying `init`. Normal `init`
  runs an ordinary read before its write, so it stops with
  `store_sqlite_error` before any writer can play back the hot journal.
  Finish or recover the journal first with the tool that left it, or trigger
  SQLite rollback recovery by running one read query on a read-write
  connection — a bare open and close leaves the journal intact — e.g.
  `sqlite3 "<home>/registry.db" 'PRAGMA user_version;'` (or, for Rust callers
  of `constellation-store`, `Store::write` with a no-op closure, which replays
  the journal, switches back to WAL, and keeps both sidecars in one call).
  Beside a populated registry, a read query leaves clean residue (such as a
  zero-header `PERSIST`-mode journal) in place, so only a hot journal needs
  this step; beside a zero-page database, the same query can instead remove
  the remnant journal. After the shell
  query clears the hot `registry.db-journal`, retry a same-home `init` (to
  restore WAL mode and both sidecars) and repeat the read. (If both `-wal`
  and `-shm` are already present beside a hot `registry.db-journal`, strict and
  ordinary reads report `store_sqlite_error` rather than
  `store_wal_unavailable`, and the same journal-recovery prerequisite applies.)

Within one process (`constellation mcp`), a read ends before a later write
begins, so a write after reads succeeds.

## Audit log

`audit.jsonl` holds a start and an outcome for each mutating command,
linked by an ID. Format 6 records the surface, self-reported actor, host
effective user ID (where available), the instruction's session and message
IDs (`null` when the client sent none), command, status, target, error code,
and duration. It never holds argument values or error messages.

Older lines remain readable. If the start cannot be written, the command fails
before running; if the outcome cannot be written, the command keeps its result
and reports a warning on stderr.

## Troubleshooting

Exit status is 0 on success, 1 when a command fails and 2 on a usage error;
the kit maps each kind of failure to its code.
If a file cannot be found, check the resolved home directory (`status`
prints it) and use `--root <DIR>` to select a different one.

The guide's `references/recovery.md` and `references/recovery-store.md` list
each error code with its fix. Tool install codes are in
`references/recovery-tool-installs.md`, and template codes are in
`references/recovery-templates.md`. If the CLI refuses a file's permissions,
follow the remedy in the error. The store creates its own directories and
files with owner-only modes on Unix.

A strict read of the registry reports a different code for each of these
states:

| Registry | Strict read |
|---|---|
| Zero-byte `registry.db`, no nonempty write-ahead log | Empty store. `init --dry-run` prints a plan even with no sidecars |
| Nonempty write-ahead log beside a registry shorter than two bytes | `store_corrupt` |
| Healthy registry missing `registry.db-wal` or `registry.db-shm`, with or without a journal | `store_wal_unavailable`. This is not an empty or damaged registry |
| Both sidecars exist, but the log cannot be read without recovery | `store_wal_unavailable`. The main file is not served |
| Damaged `registry.db` with a sidecar missing and no `registry.db-journal` | `store_corrupt` when the file is not a database or `registry.db-wal` is absent or empty; `store_wal_unavailable` for other damage with content in `registry.db-wal`. Do not delete `registry.db` without a yes |
| Damaged `registry.db` with a sidecar missing and a `registry.db-journal` | `store_wal_unavailable`. Leave the journal intact and follow the steps below |

Make an unreadable sidecar owner-readable before retrying the read. Leave any
`registry.db-journal` intact. Without one, or with clean journal residue
(such as a zero-header journal left by a committed SQLite `PERSIST`-mode
transaction), an ordinary same-home `constellation init` restores the missing
sidecars, and you can retry the read.

Use the same `--root`, `CONSTELLATION_ROOT` or default `~/.constellation` for
that `init`. Other writing commands may call the strict read first and refuse
with `store_wal_unavailable`.

With a hot `registry.db-journal`, recover it first, then retry same-home
`init` and the read. `init` stops with `store_sqlite_error` before its write
can play back the journal. Finish the journal with the tool that left it, run
one read query on a read-write SQLite connection such as
`sqlite3 "<home>/registry.db" 'PRAGMA user_version;'`, or call `Store::write`
with a no-op closure from Rust.

A bare open and close leaves the journal intact. See
[Configuration](#configuration) and `references/recovery-store.md` for details.
