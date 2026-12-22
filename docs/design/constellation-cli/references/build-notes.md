---
type: design
summary: "Where the parts of the Constellation CLI go in this repository, how to add a command or a status subject, the error-code style, goldens, and how to verify setup recovery."
created_date: 2026-12-12
updated_date: 2026-12-22
---

# Constellation CLI build notes

How the [design](../2_design.md) maps onto this repository, for maintainers. The layer rules themselves are in [ARCHITECTURE.md](../../../../ARCHITECTURE.md).

## Where things go

| Part | Place |
|---|---|
| An app (one subject: `home`, `tool`, `status`, `hub`, `node`, `template`, `catalog`, `plugin`) | `crates/constellation-core/src/app/<subject>/`: `mod.rs` with `Command`, `Outcome`, `Error`, the `App` impl and `exec`; one file per flow; pure rules in `rule/` |
| A table | `crates/constellation-store/src/driver/sqlite/schema/<table>.rs`, listed in `schema/mod.rs`. Every table of the design is already created; a later stage adds a step only for a change |
| A record's queries | `crates/constellation-store/src/repository/<record>.rs`, reached as `snapshot.<record>()` and `tx.<record>()` |
| A record shape | `crates/constellation-store/src/contract/` |
| Files under the home directory or a workspace | the store's `tree` module, through the core's `FileTree` port |
| Another program, Git, random bits, a release key | `crates/constellation-system`, through the core's `Runner`, `Repository`, `Entropy` and `Verifier` ports |
| A command's flags, help and handler | `crates/constellation/src/command/<noun>.rs` (a directory once it outgrows one file) |
| Its payload and human view | `crates/constellation/src/output/<noun>.rs` |
| Its MCP tool | one line in `crates/constellation/src/mcp/mod.rs` |

## Adding a command

1. Add the variant to the app's `Command`, its arm in `App::run`, and its audit rule in `Command::audit`: a command that writes is audited unless it is a dry run.
2. Write the flow against `ctx.state()` (the `Host`): `host.store()` for the registry, the ports for everything else, `host.mint_id(now)` for a new workspace id.
3. Add the `Args` struct (derive `Args`, `Deserialize`, `JsonSchema`; every flag's help ends in `[default: …]`), the variant on the noun's enum, and the mapping to the app's command.
4. Add the payload, its `From` impl and its view, then one `tool::<Args>` line in `mcp::tools`.
5. Run `make goldens UPDATE=1` and review the diff of `crates/constellation/tests/goldens/`.

Tests run flows against `constellation_core::fake` (the `test-support` feature) and a real registry in a temporary directory; the binary's tests use a stand-in `curl` and releases signed with the test key in `crates/constellation-system/testdata/`.

## Error codes

Each unit keeps a typed `Error` with a `code()` in `snake_case` (`tool_external`, `checksum_mismatch`) and a `kind()`, translated once into `cw_base::Error`. A message names the path, the version and the command that fixes it, so most codes need no hint. A hint the message cannot carry goes in `HINTS` in `crates/constellation/src/error.rs`. The guide's `references/recovery.md` and `references/recovery-store.md` list every code an agent meets, except the tool install codes in `references/recovery-tool-installs.md` and the template codes in `references/recovery-templates.md`; a new code adds a row to the file that names its subject.

## Extending `status`

`status` holds no rule of its own subjects. Each app exports an `inspect(ctx)` returning its part of the report and a list of `Next` steps, each with a `Rank`. `app/status/show.rs` merges the steps and `next::ordered` sorts them by rank, so what unblocks the most comes first. A new subject (Hubs, for example):

1. adds a `Rank` variant in `crates/constellation-core/src/next.rs` at its place in the order;
2. exports `inspect` from its app;
3. adds its field to `status::Report` and one call in `show.rs`;
4. adds its part to `StatusPayload` and the status view.

## Tree digest

`constellation_store::digest::tree(root, exclude)` is the design's digest. It returns the digest and the top-level names it left out; `digest::TOOL_OWNED` (`.git`, `.orbit`) is the exclusion a template snapshot uses. The bytes hashed are a header line `constellation tree 1\n`, then each entry sorted by its path's bytes:

- `dir <path>\0`;
- `file x <path>\0` or `file - <path>\0` (executable or not), then the 32 raw bytes of the file's SHA-256;
- `link <path>\0<target>\0`.

Paths are relative, `/`-separated and UTF-8; anything else (a device, a socket, a name that is not UTF-8) is refused. The module's tests pin one golden digest.

## Runtime boundaries

- **Scope (STD-01 R28).** `--root` or `CONSTELLATION_ROOT` names the registry home: the registry, audit log, config, templates and staging live there. `hub` and `node` `init` and `register` both read the caller-selected workspace path, which may lie outside that home (`hub/setup.rs:check` resolves it with `hub/setup.rs:place`/`hub/setup.rs:place_of`; what each form writes there is in the next bullet). A scoped run links the guide skill only into `--skill-dir` (`home/init.rs:link_skill`); without `--skill-dir` no provider link is made. `plugin install`, `upgrade` and `uninstall` run Orbit with `ORBIT_ROOT` set to `<home>/orbit` (or to an `ORBIT_ROOT` inside the home), and refuse one outside it, or dangling, with `plugin_orbit_outside_scope`, and a final symlink in any spelling (`link`, `link/`, `link/.`) even to a directory inside it with `plugin_orbit_root_linked`. Hub and node discovery and binding use the same scoped Orbit root and refusal checks, including in dry runs. Unscoped binding uses `ORBIT_ROOT` or `~/.orbit`. Orbit may create its workspace at the caller-selected path. Reads outside the home include the caller-selected workspace path; the registered path of a node's Hub, whose manifest a node reads and updates and whose generated index block it may sync (`hub/setup.rs:hub_manifest`, `hub/setup.rs:resolve_hub`); a local directory named as a `template register` source (walked and checked at `template/register.rs:read_source`, and hashed again on an unchanged re-register at `template/register.rs:unchanged`); a `git+` source fetched through the repository port (`template/register.rs:stage_git`); what the environment names (`PATH`, `HOME`, `PWD`, each tool's root variable and each provider's folder via `host::MACHINE_VARS`).
- **Setup writes.** `init` creates the path when it is missing (`hub/setup.rs:create`, step Create, which runs only for `init`), runs `git init` and lays its template over it. An `init` of a name the registry does not hold refuses a non-empty directory (`TargetNotEmpty`, `hub/setup.rs:check`), so it takes only a missing or empty one. `register` refuses a missing path with `path_missing` (`hub/setup.rs:check`) and never creates one. Inside an existing directory it writes the workspace manifest when that differs and syncs an existing Hub index block when its generated markers are present. Hub `init` creates a missing `INDEX.md`; Hub `register` and node `init` or `register` leave a missing index absent, and every form leaves an existing index without generated markers alone. Node `init` and `register` write the node entry to the Hub `constellation.toml` manifest and sync its generated index block when present (`hub/setup.rs:identify_files`). Binding runs `orbit workspace init` when Orbit has no workspace at the path (unless `--without-orbit`); the Orbit commands a scoped run prints are in the next bullet. Only `init` writes Formation files, and only when Formation is selected: it creates `docs/domain/formation-house.md` if missing and adds a link to a regular `AGENTS.md` that does not already name the file; a missing or linked `AGENTS.md` is left alone (`hub/setup.rs:tools`, `hub/file.rs:formation_house`). A Hub `register` also re-registers eligible existing node directories listed in its manifest (`hub/setup.rs:restore_nodes`); this uses Orbit adopt-only mode, binding a workspace already known at each path and not creating one when none is known.
- **Orbit commands in a scoped run.** The Hub and node outputs listed here embed the registry as `--root`: `orbit --root <registry> ...`. The registry is the one the run selects: the `ORBIT_ROOT` the run captured, else `<home>/orbit`. The default applies only when no override was captured (the machine's `set_dir`, read by `scoped_root`); a captured override is never replaced by the default, even when it lies outside the home. Validated calls check the same root with `orbit_root` (`tool/mod.rs:orbit_root`) before they run. A root outside the home, a dangling one, or one with a `..` component is refused with `plugin_orbit_outside_scope`; a root that is a link in any spelling (`link`, `link/`, `link/.`) is refused with `plugin_orbit_root_linked` when the link stays inside the home, and with `plugin_orbit_outside_scope` when it leads out. A refused call runs no Orbit command and does not fall back to `<home>/orbit`. Display-only text does not validate: `scoped_root` (`tool/mod.rs:scoped_root`) returns the chosen spelling with trailing separators and `.` dropped, and the printed `--root` is shell-quoted by `next::shell_quote` when the path needs it. So the report helper (`hub/orbit.rs:144`, used at `hub/report.rs:363`) prints an outside override as written, although a validated call to that root is refused. The outputs are: the `orbit_not_ready` remedy, `init --non-interactive --machine-name <name> --task-prefix <ABC>` (`hub/orbit.rs:67`); the `orbit_name_taken` remedy, `workspace init --name <other>`, run in the workspace (`hub/setup.rs:1459`); the `--mcp` step, `workspace init --mcp    # in <path>`, printed by the Hub and node setup, report and update flows (`hub/setup.rs:1609`, `hub/setup.rs:1627`, `hub/report.rs:363`, `hub/update.rs:271`, `hub/rule.rs:204`); the command an `orbit_failed` error names for `workspace init --name ... --base-branch ...` (`hub/orbit.rs:131`); and, in a scoped dry run, the `orbit` step's `detail` for the planned `workspace init --name ... --base-branch ...` command (`hub/setup.rs:1713`). The dry-run detail is displayed, not run. Unscoped, these commands are bare `orbit ...`. Other Orbit texts stay bare in a scoped run and are not covered by this list: the discovery label `orbit workspace list --json` (`hub/orbit.rs:95`), the post-init lookup label `orbit workspace init` (`hub/setup.rs:1470`), the tool status and install first-run line `orbit init --non-interactive ...` (`tool/rule/recipe.rs` `first_run`, printed through `tool/probe.rs:219` and `tool/install.rs:157`), the validation command shown by `plugin show --source`, `orbit plugin validate <staged> --render` (`plugin/find.rs:308`), and the install/upgrade plan steps that say to run `orbit plugin upgrade ...` and `orbit plugin add ...` (`plugin/install.rs:199,204`). Plugin follow-ups set an `ORBIT_ROOT` prefix whose value uses `next::shell_quote`; single quotes are emitted only when the root path needs shell quoting (`plugin/find.rs:175`).
- **Tools not yet manageable.** Only Orbit is managed by this CLI today, so only Orbit installs. Canon, Scribe and Formation are refused with `tool_not_manageable` and their own npm command, and are reported as external once installed that way. That state describes CLI support, not whether an upstream release is signed.
- **The test release key.** The binary trusts a test key only when built with `constellation-system`'s `test-release-key` feature, which only the binary's dev-dependency turns on.
- **The registry in tests.** The registry stays the concrete `Store` (STD-02 R42); tests open a real one in a temporary directory instead of a fake.
- **The guide skill.** `init` writes `SKILL.md` and `references/`; the skill's `evals/` stay in the repository. Rerunning `init` removes each entry under the managed guide directory that this build does not ship, including one a user added (a file dropped from a later version, a directory holding no shipped file, a link). A directory holding no shipped file is one `removed` step for the whole directory, so `assets/form.md` is reported as `assets`; an extra inside a directory that holds a shipped file gets its own step (`home/init.rs:stale_skill_entries`). When anything is stale, `home/init.rs:write_skill` clears the whole directory and writes the shipped files again; otherwise it writes only the files that differ. A name that is not UTF-8 gets no step, because `tree::list` leaves it out (`port/local.rs`, the store's `tree` module), so it survives unless a clear happens, and then it is deleted with the rest. The provider links into the directory are left in place. A dry run only reports the planned removals and removes nothing.

## Recovery and source checks

Run `make ci` for the local gate. The core workspace, catalog and tool tests interrupt a single operation on a test host, repeat it and compare the resulting registry and file tree with a clean run. The Orbit fake records each handoff so the tests can detect duplicate installations after an interrupted registry write.

The binary workspace tests use a local bare Git repository. They compare directory and Git digests, advance the branch, check for source drift, register the original commit again and verify that a link cannot leave the selected subtree.
