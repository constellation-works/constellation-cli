---
type: design
summary: "Where the parts of the Constellation CLI go in this repository, how to add a command or a status subject, the error-code style, goldens, and how to verify setup recovery."
created_date: 2026-12-12
updated_date: 2026-12-30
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

- **Scope (STD-01 R28).** `--root` or `CONSTELLATION_ROOT` names the registry home: the registry, audit log, config, templates and staging live there. `hub` and `node` `init` and `add` both read the caller-selected workspace path, which may lie outside that home (`hub/setup.rs:check` resolves it with `hub/setup.rs:place`/`hub/setup.rs:place_of`; what each form writes there is in the next bullet). A scoped run links the guide skill only into `--skill-dir` (`home/init.rs:link_skill`); without `--skill-dir` no provider link is made. `plugin install`, `upgrade` and `uninstall` run Orbit with `ORBIT_ROOT` set to `<home>/orbit` (or to an `ORBIT_ROOT` inside the home), and refuse one outside it, or dangling, with `plugin_orbit_outside_scope`, and a final symlink in any spelling (`link`, `link/`, `link/.`) even to a directory inside it with `plugin_orbit_root_linked`. Hub and node discovery and binding use the same scoped Orbit root and refusal checks, including in dry runs. Unscoped binding uses `ORBIT_ROOT` or `~/.orbit`. Orbit may create its workspace at the caller-selected path. Reads outside the home include the caller-selected workspace path; the registered path of a node's Hub, whose manifest a node reads and updates and whose generated index block it may sync (`hub/setup.rs:hub_manifest`, `hub/setup.rs:resolve_hub`); a local directory named as a `template add` source (walked and checked at `template/register.rs:read_source`, and hashed again on an unchanged re-register at `template/register.rs:unchanged`); a `git+` source fetched through the repository port (`template/register.rs:stage_git`); what the environment names (`PATH`, `HOME`, `PWD`, each tool's root variable and each provider's folder via `host::MACHINE_VARS`).
- **Setup writes.** `init` creates the path when it is missing (`hub/setup.rs:create`, step Create, which runs only for `init`), runs `git init` and lays its template over it. An `init` of a name the registry does not hold refuses a non-empty directory (`TargetNotEmpty`, `hub/setup.rs:check`), so it takes only a missing or empty one. `add` refuses a missing path with `path_missing` (`hub/setup.rs:check`) and never creates one. Inside an existing directory it writes the workspace manifest when that differs and syncs an existing Hub index block when its generated markers are present. Hub `init` creates a missing `INDEX.md`; Hub `add` and node `init` or `add` leave a missing index absent, and every form leaves an existing index without generated markers alone. Node `init` and `add` write the node entry to the Hub `constellation.toml` manifest and sync its generated index block when present (`hub/setup.rs:identify_files`). Binding runs `orbit workspace init` when Orbit has no workspace at the path (unless `--without-orbit`); the Orbit commands a scoped run prints are in the next bullet. Only `init` writes Formation files, and only when Formation is selected: it creates `docs/domain/formation-house.md` if missing and adds a link to a regular `AGENTS.md` that does not already name the file; a missing or linked `AGENTS.md` is left alone (`hub/setup.rs:tools`, `hub/file.rs:formation_house`). A Hub `add` also re-registers eligible existing node directories listed in its manifest (`hub/setup.rs:restore_nodes`); this uses Orbit adopt-only mode, binding a workspace already known at each path and not creating one when none is known.
- **Orbit commands in a scoped run.** `orbit_command` in `tool/mod.rs` formats the scoped `--root` prefix and shell-quotes the root when needed. The Hub's `Orbit::command` and `Orbit::try_command` wrappers in `hub/orbit.rs` use that formatter (`tool::orbit_command` and `tool::try_orbit_command`), as does the not-ready remedy in `plugin/orbit.rs`. `scoped_root` chooses the captured `ORBIT_ROOT` when present and defaults to `<home>/orbit`. `orbit_scope` includes the checked root only for a scoped run. `orbit_root` validates the root before a scoped call. A root outside the home, a dangling one, or one with a `..` component is refused with `plugin_orbit_outside_scope`; a root that is a link in any spelling (`link`, `link/`, `link/.`) is refused with `plugin_orbit_root_linked` when the link stays inside the home, and with `plugin_orbit_outside_scope` when it leads out. A refused call runs no Orbit command and does not fall back to `<home>/orbit`.

  The `workspace`, `plugin` and `tool` CLI fixtures check the selected paths before replacing temporary locations with placeholders. Each compares its complete set of observations with its [inventory golden](../../../../crates/constellation/tests/goldens/output/orbit-command-inventory/) through `cw_testkit::Goldens`. After an intended change, run `make goldens UPDATE=1` to update the goldens and regenerate this table, then review the diff. `make docs-check` checks that this table matches the goldens.

  <!-- BEGIN GENERATED ORBIT COMMAND INVENTORY -->

  | CLI output | Role | Root selector | Example |
  |---|---|---|---|
  | Failed post-init lookup | Diagnostic label | Bare | `orbit workspace init` |
  | Failed workspace discovery | Diagnostic label | Bare | `orbit workspace list --json` |
  | Failed workspace init action | Runnable command | `--root` | `orbit --root <orbit-root> workspace init --name workshop --base-branch main` |
  | Hub and node setup remedy | Runnable command | `--root` | `orbit --root <orbit-root> init --non-interactive --machine-name <name> --task-prefix <ABC>` |
  | Hub setup MCP step | Runnable command | `--root` | `cd <workspace> && orbit --root <orbit-root> workspace init --mcp` |
  | Node setup MCP step | Runnable command | `--root` | `cd <workspace> && orbit --root <orbit-root> workspace init --mcp` |
  | Scoped setup dry-run Orbit step | Display-only detail | `--root` | `orbit --root <orbit-root> workspace init --name workshop --base-branch main` |
  | Workspace name collision remedy | Runnable command | `--root` | `orbit --root <orbit-root> workspace init --name <other>` |
  | Plugin detail enable follow-up | Runnable command | `ORBIT_ROOT` | `ORBIT_ROOT=<custom-orbit-root> orbit plugin enable release-notes` |
  | Plugin detail show follow-up | Runnable command | `ORBIT_ROOT` | `ORBIT_ROOT=<custom-orbit-root> orbit plugin show release-notes` |
  | Plugin install plan handoff | Runnable command | `--root` | `orbit --root <custom-orbit-root> plugin add <staged-plugin>` |
  | Plugin setup remedy | Runnable command | `--root` | `orbit --root <orbit-root> init --non-interactive --machine-name <name> --task-prefix <ABC>` |
  | Plugin source validation | Runnable command | Bare | `orbit plugin validate <staged-plugin> --render` |
  | Plugin upgrade plan handoff | Runnable command | `--root` | `orbit --root <custom-orbit-root> plugin upgrade release-notes <staged-plugin>` |
  | Orbit tool first-run recipe | Runnable command | Bare | `orbit init --non-interactive --machine-name <name> --task-prefix <ABC>` |

  <!-- END GENERATED ORBIT COMMAND INVENTORY -->

  Run a workspace init remedy or retry from the target workspace. The setup dry run shows the planned Orbit binding without running it. Constellation's discovery error also gives a Constellation retry command.

  Step 5 of the plugin install and upgrade plans composes the shell-quoted staged path with `tool::try_orbit_command` over the checked scope, inside `render_path_command`, in `plugin/install.rs` (`steps`). The human and JSON plans show the same command and select the registry the confirmed operation uses. The registry and staging directory are each quoted as one shell argument. A registry spelling that is not UTF-8 keeps its exact bytes in that argument (each invalid byte as a POSIX `printf` octal escape). Unscoped plans and workspace setup commands omit the `--root` prefix. The bare source validation command uses the Orbit root of the caller's environment. Plugin detail follow-ups quote the `ORBIT_ROOT` value when needed. Tool status and install output use the same first-run recipe.

  Display-only formatting does not validate. The `scoped_root` helper in `tool/mod.rs` returns the chosen spelling with trailing separators and `.` dropped. `hub/orbit.rs::scope` returns that spelling as an optional `PathBuf` without validating it, and `hub/report.rs` formats it into the MCP command through `tool::try_orbit_command` and `rule::tool_command`. The Hub and node `show` and `inspect` entry points call `orbit_list` first. With at least one registered workspace it calls `Orbit::find_in`, whose `orbit_root` check refuses an outside root with `plugin_orbit_outside_scope` before the report generates the MCP command. An empty registry asks Orbit nothing and has no workspace details to format.
- **Signed tool releases.** All four tools support managed installation and upgrades. Orbit ships a tar archive. Canon, Scribe and Formation ship standalone executables. The installer checks the tool's signature and the asset's digest before placing the executable. A missing or invalid signature stops the install.
- **The test release key.** The binary trusts a test key only when built with `constellation-system`'s `test-release-key` feature, which only the binary's dev-dependency turns on.
- **The registry in tests.** The registry stays the concrete `Store` (STD-02 R42); tests open a real one in a temporary directory instead of a fake.
- **The guide skill.** `init` writes `SKILL.md` and `references/`; the skill's `evals/` stay in the repository. Rerunning `init` deletes nothing under the guide directory (`home/init.rs:write_skill`). Each entry this build does not ship is left in place, so a file that an older version shipped stays until the user removes it. A listed extra entry gets its own `kept` step only when it does not obstruct a shipped file (`home/init.rs:extra_skill_entries`): a folder with no shipped file inside gets one step for the whole folder, not one per entry, and a name that is not UTF-8 gets none, because `tree::list` leaves it out. A file or link at a directory prefix of shipped files, such as `references`, stays in place without its own extra-entry step; each blocked shipped file instead gets a `kept` step whose detail names the obstruction (`home/init.rs:write_guide_file`). A shipped file that differs is copied to `skills/constellation-guide.saved/<file>.<sha256>` and then replaced (`home/init.rs:write_guide_file`); the CLI records no digest of what it wrote, so an unedited file from an older version is copied too. The file is `kept` instead when it cannot be read within 1 MiB, when something other than a file or its folders is in the way at the file itself or at the saved-copy destination (`home/init.rs:obstruction`), or when that destination already holds different bytes or, as an existing regular file, cannot be verified as holding the same bytes — including when its bytes match but it is unreadable to the store (for example, mode 0644), which `tree::create_file` maps to `Kept` on any read error (`home/init.rs:save_copy`); in those `kept` cases the shipped file is left alone. A filesystem error while creating the saved copy is different: `save_copy` propagates it, `init` aborts with that error instead of reporting `kept`, and the existing shipped file is left intact because `write_guide_file` replaces it only after the copy is saved. The provider links into the directory are left in place. On success, a dry run reports the same results as apply and writes nothing. A strict read of a healthy registry missing `registry.db-wal` or `registry.db-shm` fails with `store_wal_unavailable` and prints no plan. A missing registry, or a zero-byte registry without a nonempty WAL, reads as empty before the sidecar check; positively detected damage reports `store_corrupt` even with missing sidecars. A journal can prevent the damage probe. See the [registry recovery decision table](../../../../skills/constellation-guide/references/recovery-store.md#home-directory-and-registry) for the outcomes and recovery guidance. Leave any `registry.db-journal` intact: without one, or with clean journal residue (such as a zero-header journal left by a committed SQLite `PERSIST`-mode transaction), an ordinary same-home `init` restores the missing sidecars through its read-before-write check and write transaction (other writing commands may call `store.read()` first and refuse with `store_wal_unavailable`); with a hot `registry.db-journal`, recover it first (finish it with the tool that left it, trigger SQLite rollback recovery by running one read query on a read-write connection — a bare open and close leaves the journal intact — e.g. `sqlite3 "<home>/registry.db" 'PRAGMA user_version;'`, or call `Store::write` with a no-op closure from Rust) before retrying same-home `init`, because `init` calls `store.read_before_write()` before `store.write()` and stops with `store_sqlite_error` before rollback recovery can run. See [Usage's registry recovery guidance](../../../usage.md#configuration) and `skills/constellation-guide/references/recovery-store.md`.

## Recovery and source checks

Run `make ci` for the local gate. The core workspace, catalog and tool tests interrupt a single operation on a test host, repeat it and compare the resulting registry and file tree with a clean run. The Orbit fake records each handoff so the tests can detect duplicate installations after an interrupted registry write.

The binary workspace tests use a local bare Git repository. They compare directory and Git digests, advance the branch, check for source drift, register the original commit again and verify that a link cannot leave the selected subtree.
