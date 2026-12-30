# Recovery

Match the `code` field of the error (`--json` puts it on stderr) to a row, and run the fix. A code not listed here: show the user the error text, which names the path or command involved.

## Contents

- [Home directory and registry](#home-directory-and-registry)
- [Tool installs](#tool-installs)
- [Catalogs and plugins](#catalogs-and-plugins)
- [Hubs and nodes](#hubs-and-nodes)
- [Workspace Orbit retries](#workspace-orbit-retries)
- [Templates](#templates)
- [Programs the CLI runs](#programs-the-cli-runs)
- [Command line, output and MCP](#command-line-output-and-mcp)

## Home directory and registry

Home directory, registry and store codes are in [`recovery-store.md`](recovery-store.md).

## Tool installs

Tool install codes are in [`recovery-tool-installs.md`](recovery-tool-installs.md).

## Catalogs and plugins

| Code | Meaning | Fix |
|---|---|---|
| `catalog_name_reserved` | `official` names the built-in catalog | Ask the user for another name |
| `catalog_url_invalid` | The address is not `https`, `http`, `ssh`, `git`, `file`, `user@host:path` or an absolute path, or it embeds credentials (a user name in `https`/`http`, a password in `ssh`) | Show the user the error, which omits the credentials; for embedded credentials, ask for the address without them. Credentials go in a Git credential helper or SSH agent; never ask for a password, token or key |
| `catalog_exists` | The name is taken by a catalog from another address | Ask the user for another name, or `catalog remove` the old one with their yes |
| `catalog_changed` | The catalog changed during the operation | Run `constellation catalog show <name>`, then retry if appropriate |
| `catalog_unknown` | No catalog has that name | `constellation catalog list`, then use a listed name |
| `catalog_not_fetched` | The catalog's data has not been fetched | Run the `catalog fetch` command the error names |
| `catalog_invalid` | The repository has no valid `catalog.toml` | Show the user the error; the catalog's publisher must fix it |
| `catalog_fetch_failed` | A named fetch's Git operation failed. A bulk `catalog fetch` wraps per-catalog failures under this code; read each catalog's detail, which can describe a state change rather than a Git failure. | For a named fetch, check the network and address; data fetched before is kept. For a bulk fetch, follow each catalog's detail. If it says the catalog changed, run `constellation catalog show <name>`, then retry if appropriate. |
| `catalog_builtin` | The official catalog cannot be removed | Nothing to do |
| `catalog_in_use` | Plugins installed from the catalog are recorded | `plugin uninstall` them first, with the user's yes |
| `plugin_unknown`, `plugin_version_unknown` | The catalog does not offer that plugin or version | `constellation plugin search`, or `catalog fetch` if the catalog is old |
| `plugin_entry_rejected` | The catalog's entry for the plugin is malformed | Show the user the reason; the publisher must fix the entry |
| `digest_required` | `--confirm` was given without `--digest` | Show the user `plugin show`; the user passes the digest they inspected |
| `plugin_digest_changed` | The entry's digest differs from the one given | Show the user `plugin show` again; never copy a digest in for them |
| `plugin_digest_mismatch` | The fetched source differs from its entry; nothing was installed | Do not retry with another digest; report it to the catalog's publisher |
| `plugin_source_refused`, `plugin_fetch_failed` | The pinned source has a link, a submodule or no plugin root, or could not be fetched | Show the user the error; report it to the publisher |
| `plugin_needs_build` | The plugin needs a build step, which is not installed by this CLI | Tell the user; nothing was installed |
| `plugin_incompatible` | The version does not suit this Orbit or platform | `plugin show` names a version that suits, or upgrade Orbit with the user's yes |
| `plugin_tool_absent` | The tool the plugin extends is not installed | Run the `tool install` command the error names |
| `plugin_orbit_outside_scope` | A `--root` or `CONSTELLATION_ROOT` run was given an `ORBIT_ROOT` outside its home | Unset `ORBIT_ROOT` or point it inside the home |
| `plugin_orbit_root_linked` | A scoped run's Orbit root (`ORBIT_ROOT`, default `<home>/orbit`) is a symlink to a path inside home, with or without trailing `/` or `/.`. A real directory with either suffix is accepted; a link to a path outside home is refused as `plugin_orbit_outside_scope` | Use a real directory inside home; replace a linked default or set `ORBIT_ROOT` to an in-home directory |
| `plugin_namespace_taken` | Another plugin holds the namespace in Orbit | Show the user who holds it; only one can be installed |
| `plugin_installed` | Another version is installed | Use `plugin upgrade` |
| `plugin_not_installed` | `plugin upgrade` named a plugin this CLI did not install | Use `plugin install` |
| `orbit_failed` | Orbit refused or failed a command. A newly reserved Hub or node stays `pending` with its id; an interrupted retry preserves the row's state, which may be `ready` | Show the user Orbit's error and fix what it names (often the base branch), then follow [workspace Orbit retries](#workspace-orbit-retries) |

Successful Hub or node setup marks the row `ready` with an Orbit binding. Without one it stays `pending` until a later setup binds it, such as a workspace set up with `--without-orbit`.

## Hubs and nodes

| Code | Meaning | Fix |
|---|---|---|
| `orbit_absent` | Orbit is not installed, and a Hub or node needs it to operate | `constellation tool install orbit` with the user's yes, or re-run with `--without-orbit` and bind later |
| `orbit_not_ready` | Orbit is installed but its first run has not happened in the registry this run binds in | Ask the user for a machine name and task prefix (both permanent), then follow [workspace Orbit retries](#workspace-orbit-retries) |
| `orbit_name_taken` | Orbit uses the name at another path | Ask the user for another name, then follow [workspace Orbit retries](#workspace-orbit-retries); the CLI adopts the workspace on retry |
| `tool_absent` | A tool named in `--tool` is not installed | Install it first, with the user's yes |
| `name_required` | `init` was given no name | Pass the name, as the error shows (`<role> init <name>`) |
| `name_unreadable` | `add` could not tell the workspace's name from its path | Pass `--name` |
| `name_taken`, `path_registered` | Another workspace holds the name or the path | Pick another name, or `update --name` the other one |
| `id_duplicate` | The same id sits at two existing paths: a copied directory | `add --new-id` on the copy, with the user's yes |
| `id_conflict` | Parseable manifests disagree about a workspace id (a malformed id is `manifest_invalid`): a Hub's manifest and the directory's own `constellation.toml`, or the registry and the workspace's own file on a same-row `init` rerun (and on Hub setup and update) | Show the user both ids and decide which identity is right; nothing is rewritten until they choose. Reconcile the id in the file that is wrong. For a registry conflict, after confirming this is the intended workspace, set only its manifest id to the registry id, then re-run |
| `manifest_differs` | A flag disagrees with the workspace's own `constellation.toml` | Drop the flag, or change the file with `update` |
| `path_leaves_workspace` | A link inside the workspace (such as `docs`) leads out of it, so the Formation house file was not written | Show the user the link; remove or repoint it, then run the command again |
| `target_not_empty` | `init` was pointed at a directory with content | Use `add` for an existing directory |
| `path_relative` | A relative path has no current directory to read it against | Pass an absolute path |
| `path_missing` | `add`, or `hub update --path` or `node update --path`, was pointed at a path that is not a directory | Check the path the error names; it must exist before registering or updating |
| `hub_required`, `not_a_hub`, `workspace_unknown` | The Hub or workspace named is not registered | Run `constellation hub list` or `node list` and use a listed name |
| `not_a_node` | The workspace is not a node of any Hub | Run `constellation hub list` and `node list`; use a registered node |
| `role_differs` | The workspace exists with the other role (a Hub where a node was wanted, or the reverse) | Use the command for the role it is registered as |
| `orbit_output_invalid` | `orbit workspace list --json` printed something that is not its workspace list | Show the user Orbit's output, then re-run the `constellation` command |
| `dependency_unknown`, `dependency_cycle`, `hub_cycle` | A dependency or a parent Hub would be unknown or circular | Show the user the chain the error names |
| `manifest_invalid` | A `constellation.toml` has invalid TOML, an unsupported schema or a malformed workspace id (not `cws_` followed by a 26-character ULID), including the workspace's own file on a same-row `init` rerun | Use the diagnostic's path to find the malformed field; a Hub manifest can hold several IDs. Take the replacement id from its row: `[workspace].id` from that Hub's or node's registry row, `[[node]].id` from that member's row, `[[node]].depends_on[].id` from the referenced workspace's row. Read rows with `hub list --json` or `node list --json` against the same registry as the failed command (same `--root <DIR>`, `CONSTELLATION_ROOT`, or default root). Change only the malformed field; never substitute the Hub's id for a member or dependency id. Fix any other defect too, then retry once the manifest is valid |
| `remote_credentials` | Credentials in `--remote`, a Hub manifest's `remote`/template `source`, a node's own `constellation.toml` that `node update` writes (including the old node manifest reused when the destination has no manifest), or the recorded source of the registered template that `init` lays down (see [Legacy template source](recovery-templates.md#legacy-template-source)) | `--remote`: retry with the user's clean address. Hub entry: `node update <name> --remote <clean-address>` replaces the entry, keeping the registration; `node remove <name> --confirm` forgets it with consent — a node's record (`node show` reports `workspace_unknown`) or a nested Hub's membership — and only removal drops the node from its Hub. Workspace files stay; `add` restores the same id. Node's own file: `node update` refuses them before writing, so replace each such entry there with the user's clean address, then retry. Credentials in other entries block either change: with the manifest present, fix the rest with consent and retry; without it, the retry rebuilds from the registry, so one fix still refuses before any write — restore that file with clean addresses and retry, or escalate. Never add secrets to a new file or delete the registry. With no credential in `--remote` or the manifests, follow [Legacy template source](recovery-templates.md#legacy-template-source). Use a Git credential helper or SSH agent; never ask for secrets |
| `template_differs` | A resumed `init` names a template other than the one its workspace was started from | Run the same `init` again without `--template`, or with the name it was started from; another template cannot take its place |

An `init` rerun that refuses a malformed or foreign manifest preserves the manifest, tree and registry rows. Without `--dry-run` it can still append its audit start and failure.

## Workspace Orbit retries

After fixing the reported problem, prefer the applicable command printed by the CLI. Keep its arguments and quoting, including an Orbit `--root` or a Constellation `--root`; ask the user for each placeholder and any approval required by the skill's Rules before running it. An Orbit command uses Orbit's syntax, while a `constellation` retry uses Constellation's syntax. Tool-native `next` steps keep their own syntax and approval rules.

Choose the original registry and working directory for the retry:

1. A run scoped by Constellation `--root` or `CONSTELLATION_ROOT` uses an absolute `ORBIT_ROOT` inside the selected home if supplied, otherwise `<home>/orbit`. Scoped Orbit remedies print that registry as `orbit --root ...`; retain it. A printed Constellation retry already carries `--root <home>` for either home selector. Reapply an original absolute `ORBIT_ROOT` if the command does not carry it, including for a scoped Constellation retry.
2. An unscoped run uses the original absolute `ORBIT_ROOT`, or `$HOME/.orbit` if it was unset or relative. An unscoped printed command can be bare: ensure its environment selects that original effective registry, rather than inheriting a different retry shell's `ORBIT_ROOT`. For a Constellation retry keep it unscoped as well; do not introduce `--root` or `CONSTELLATION_ROOT`.
3. Run an actionable `orbit workspace init ...` from the target workspace directory, where it registers that directory. Run the Constellation retry from the original invocation directory so its path arguments retain their meaning. After an Orbit remedy, re-run the Constellation command with the same selectors.

The bare strings `orbit workspace list --json` and `orbit workspace init` in failure details are diagnostic labels, not commands to rerun: the first names a failed listing, the second a lookup after an init found no workspace at the path. Fix the detail and retry the printed Constellation command using the selector and directory rules above.

For an actionable unscoped `orbit workspace init --name ... --base-branch ...`, an alternative is to run the full printed command from the target directory with `ORBIT_ROOT` set to the original effective absolute registry. A bare Orbit command instead takes the retry shell's `ORBIT_ROOT`, then `~/.orbit`.

## Templates

Template codes, and the route for a registered template whose source holds credentials, are in [`recovery-templates.md`](recovery-templates.md).

## Programs the CLI runs

| Code | Meaning | Fix |
|---|---|---|
| `program_missing` | A program the step needs, such as `curl`, is not on `PATH` | Install it, then re-run |
| `program_timed_out` | A program ran past its deadline and was stopped | Re-run; a download has five minutes, anything else thirty seconds |
| `program_output_too_large` | A program printed more than the CLI reads | Show the user the error; the program is misbehaving |
| `program_start_failed` | A program the step needs could not be started | Check the program the error names is runnable, then re-run |
| `git_failed` | Git failed or returned a path or object the CLI cannot use | Check the named command or path with the user before retrying |
| `interrupted` | This process was asked to stop while a program ran | Re-run the command |
| `entropy_unavailable` | The operating system gave no random bits | Re-run; if it repeats, show the user the error |

## Command line, output and MCP

| Code | Meaning | Fix |
|---|---|---|
| `usage_error` | The command line does not parse as typed | Read the error line and the command's `--help`, then retype |
| `output_error` | The result could not be written | Show the user the error; check where it was being written |
| `output_encode_error` | The result could not be encoded as JSON | Show the user the error |
| `mcp_connection` | The MCP server's connection failed | Show the user the error; reconnect from the MCP client |
| `mcp_runtime` | The MCP server could not be served | Show the user the error; restart `constellation mcp` from the client |
| `mcp_tool_list` | The MCP tool list could not be built | Show the user the error; restart `constellation mcp` from the client |
| `tool_panicked` | An MCP tool panicked while running | Show the user the error |
