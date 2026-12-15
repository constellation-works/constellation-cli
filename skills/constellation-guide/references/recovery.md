# Recovery

Match the `code` field of the error (`--json` puts it on stderr) to a row, and run the fix. A code not listed here: show the user the error text, which names the path or command involved.

## Contents

- [Home directory and registry](#home-directory-and-registry)
- [Tool installs](#tool-installs)
- [Catalogs and plugins](#catalogs-and-plugins)
- [Hubs and nodes](#hubs-and-nodes)
- [Templates](#templates)
- [Programs the CLI runs](#programs-the-cli-runs)

## Home directory and registry

| Code | Meaning | Fix |
|---|---|---|
| `no_data_dir` | Neither `--root`, `CONSTELLATION_ROOT` nor `HOME` names a home | Pass `--root <dir>` |
| `store_permissions` | The home directory or the registry is open to other users | `chmod 700 <home>` and `chmod 600 <home>/registry.db`, then re-run |
| `store_locked` | Another `constellation` command holds the home directory | Wait for it to finish, then re-run |
| `store_too_new` | The registry was written by a newer `constellation` | Upgrade the CLI; never delete the registry for this |
| `store_corrupt`, `store_bad_record` | The registry cannot be read | Show the user the error; do not delete `registry.db` without their yes |
| `config_invalid` | `config.toml` does not parse | Show the user the line the error names; the file is theirs to fix |
| `path_occupied` | Something that is not the CLI's own is where `init` would write | Show the user the path; it is kept, never overwritten |
| `io_error` | A file could not be read or written | Check the path the error names exists and is writable |

## Tool installs

| Code | Meaning | Fix |
|---|---|---|
| `tool_not_manageable` | The tool's releases are not signed | Use the install command the error names, with the user's yes |
| `tool_external` | Another channel installed the tool | Use the owner's command the error names; the CLI leaves it alone |
| `tool_altered` | A managed binary no longer matches its receipt | `constellation tool uninstall <tool> --confirm`, then `constellation tool install <tool>`, with the user's yes |
| `tool_needed` | Another installed tool needs this one | Uninstall the dependent tool first, or keep this one |
| `tool_not_installed` | `tool upgrade` named a tool that is not installed | `constellation tool install <tool>`, with the user's yes |
| `confirm_required` | The command deletes files | Run the `--dry-run` form, show it, and add `--confirm` only with the user's yes |
| `signature_invalid`, `signature_key_untrusted` | The release's checksum list is not signed by a trusted key | Do not install it by other means; report it to the tool's maintainers |
| `checksum_mismatch`, `checksum_missing` | The download does not match the signed list | Re-run once; if it repeats, report it to the tool's maintainers |
| `version_mismatch`, `archive_without_binary` | The new binary is not the version asked for, or is missing | The version in use is unchanged; report it to the tool's maintainers |
| `release_unresolved`, `download_failed` | The release could not be found or fetched | Check the network, then re-run; `--version <v>` names a release directly |
| `platform_unsupported` | No release is built for this machine | Install the tool by its own channel |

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
| `orbit_failed` | Orbit refused or failed a command. A newly reserved Hub or node stays `pending` with its id; an interrupted retry preserves the row's state, which may be `ready` | Show the user Orbit's error. Once what it names is fixed (often the base branch), re-run the scoped `orbit --root ...` command from that workspace's directory, keeping `--root`, or re-run the `constellation` command. For an unscoped `orbit workspace init ...`, retry the `constellation` command or run the full command in that workspace directory with `ORBIT_ROOT` set to the original effective absolute registry (original absolute `ORBIT_ROOT`, else absolute `$HOME/.orbit`), overriding that shell: `ORBIT_ROOT='<dir>' orbit workspace init --name ... --base-branch ...`. A bare command uses the retry shell's `ORBIT_ROOT`, or `~/.orbit` without one, whatever the directory. A bare `orbit workspace list --json` or `orbit workspace init` is a label for the failed step, not a command: fix what the detail names and re-run the `constellation` command |

Successful Hub or node setup marks the row `ready` with an Orbit binding. Without one it stays `pending` until a later setup binds it, such as a workspace set up with `--without-orbit`.

## Hubs and nodes

- A scoped run's Orbit remedies (the `orbit_not_ready` and `orbit_name_taken` commands, and the scoped `orbit_failed` command) name their registry with `--root '<registry>'`. Orbit takes its root from `--root`, then the shell's `ORBIT_ROOT`, then `~/.orbit`.
- Without `--root`, a remedy acts on that other registry, not the one this run binds in, so the retry can fail the same way. `init` may set up the user's own Orbit, whose machine name and task prefix are permanent; `workspace init` may register the workspace there.
- Keep `--root` on an actionable remedy, and run it as printed; run `workspace init` from that workspace's directory.
- Two bare Orbit labels stay without `--root` in a scoped run and are not commands to rerun: `orbit workspace list --json` names the failed listing step, and `orbit workspace init` names the lookup after an init that listed no workspace at the path. Running either addresses the shell's Orbit registry. Fix what the error's detail names and re-run the `constellation` command instead.

| Code | Meaning | Fix |
|---|---|---|
| `orbit_absent` | Orbit is not installed, and a Hub or node needs it to operate | `constellation tool install orbit` with the user's yes, or re-run with `--without-orbit` and bind later |
| `orbit_not_ready` | Orbit is installed but its first run has not happened in the registry this run binds in | Ask the user for a machine name and a task prefix (both permanent), then run the command the error names. In a `--root` or `CONSTELLATION_ROOT` run it is `orbit --root '<home>/orbit' init --non-interactive --machine-name <name> --task-prefix <ABC>` (or the run's `ORBIT_ROOT`), never bare `orbit init`, which sets up the shell's registry and leaves the retry blocked; unscoped it is `orbit init ...` |
| `orbit_name_taken` | Orbit uses the name at another path | Run the command the error names (`orbit workspace init --name <other>`, with the same `--root '<registry>'` in a scoped run, never bare) in the workspace, then re-run; the CLI adopts it |
| `tool_absent` | A tool named in `--tool` is not installed | Install it first, with the user's yes |
| `name_taken`, `path_registered` | Another workspace holds the name or the path | Pick another name, or `update --name` the other one |
| `id_duplicate` | The same id sits at two existing paths: a copied directory | `register --new-id` on the copy, with the user's yes |
| `id_conflict` | Parseable manifests disagree about a workspace id (a malformed id is `manifest_invalid`): a Hub's manifest and the directory's own `constellation.toml`, or the registry and the workspace's own file on a same-row `init` rerun (and on Hub setup and update) | Show the user both ids and decide which identity is right; nothing is rewritten until they choose. Reconcile the id in the file that is wrong. For a registry conflict, after confirming this is the intended workspace, set only its manifest id to the registry id, then re-run |
| `manifest_differs` | A flag disagrees with the workspace's own `constellation.toml` | Drop the flag, or change the file with `update` |
| `path_leaves_workspace` | A link inside the workspace (such as `docs`) leads out of it, so the Formation house file was not written | Show the user the link; remove or repoint it, then run the command again |
| `target_not_empty` | `init` was pointed at a directory with content | Use `register` for an existing directory |
| `hub_required`, `not_a_hub`, `workspace_unknown` | The Hub or workspace named is not registered | Run `constellation hub list` or `node list` and use a listed name |
| `dependency_unknown`, `dependency_cycle`, `hub_cycle` | A dependency or a parent Hub would be unknown or circular | Show the user the chain the error names |
| `manifest_invalid` | A `constellation.toml` has invalid TOML, an unsupported schema or a malformed workspace id (not `cws_` followed by a 26-character ULID), including the workspace's own file on a same-row `init` rerun | Use the diagnostic's path to find the malformed field; a Hub manifest can hold several IDs. Take the replacement id from its row: `[workspace].id` from that Hub's or node's registry row, `[[node]].id` from that member's row, `[[node]].depends_on[].id` from the referenced workspace's row. Read rows with `hub list --json` or `node list --json` against the same registry as the failed command (same `--root <DIR>`, `CONSTELLATION_ROOT`, or default root). Change only the malformed field; never substitute the Hub's id for a member or dependency id. Fix any other defect too, then retry once the manifest is valid |
| `remote_credentials` | Credentials in `--remote` or a Hub manifest's `remote`/template `source` | `--remote`: retry with the user's clean address. Legacy node: `node update <name> --remote <clean-address>` replaces its entry; `node remove <name> --confirm` intentionally removes it with user consent. Credentials in other entries block either change; correct them in the manifest with consent. Use a Git credential helper or SSH agent; never ask for secrets |

An `init` rerun that refuses a malformed or foreign manifest preserves the manifest, tree and registry rows. Without `--dry-run` it can still append its audit start and failure.

## Templates

| Code | Meaning | Fix |
|---|---|---|
| `template_corrupt` | A snapshot no longer matches its digest | `constellation template register <name> <source> --refresh` |
| `template_unknown`, `template_kind_mismatch` | No template of the needed kind has the name | Use one `constellation template list --kind <kind>` shows |
| `template_name_reserved` | Names starting `constellation-` belong to the built-in templates | Pick another name |
| `template_source_differs` | The name is registered from another source | Pick another name, or `template remove` the old one with the user's yes |
| `template_source_invalid` | A Git template source embeds credentials (a user name in `https`/`http`, a password in `ssh`) | Register it without them, keeping any `git+` prefix; credentials go in a Git credential helper or SSH agent. Never ask for a password, token or key |
| `template_has_identity` | The source holds a `constellation.toml`: it is a copied workspace | Register a directory that is a template, not a workspace |
| `template_link_escapes` | A link in the source points outside it, directly or through other links, or links loop | Show the user the link; it is refused |
| `template_kind_missing` | Neither a manifest nor `--kind` says what it makes | Pass `--kind hub` or `--kind node` |
| `template_digest_mismatch` | The tree's digest, or a registered name's, is not the one `--digest` named | Do not register it; the source is not what was shared. For a registered name whose source has moved on, `--refresh` reads it again |
| `template_revision_differs` | A registered Git template is pinned to another commit than `--revision` | `constellation template register <name> <source> --revision <commit> --refresh` with the user's yes |

## Programs the CLI runs

| Code | Meaning | Fix |
|---|---|---|
| `program_missing` | A program the step needs, such as `curl`, is not on `PATH` | Install it, then re-run |
| `program_timed_out` | A program ran past its deadline and was stopped | Re-run; a download has five minutes, anything else thirty seconds |
| `program_output_too_large` | A program printed more than the CLI reads | Show the user the error; the program is misbehaving |
