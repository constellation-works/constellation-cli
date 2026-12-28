# Recovery: templates

Codes from `template` commands, and from `hub init` or `node init` when they lay down a registered template.

## Templates

| Code | Meaning | Fix |
|---|---|---|
| `template_corrupt` | A snapshot no longer matches its digest | `constellation template add <name> <source> --refresh` |
| `template_unknown`, `template_kind_mismatch` | No template of the needed kind has the name | Use one `constellation template list --kind <kind>` shows |
| `template_name_reserved` | Names starting `constellation-` belong to the built-in templates | Pick another name |
| `template_source_differs` | The name is registered from another source | Pick another name, or `template remove` the old one with the user's yes |
| `template_source_invalid` | A Git template source embeds credentials (a user name in `https`/`http`, a password in `ssh`) | Register it without them, keeping any `git+` prefix; credentials go in a Git credential helper or SSH agent. Never ask for a password, token or key |
| `template_has_identity` | The source holds a `constellation.toml`: it is a copied workspace | Register a directory that is a template, not a workspace |
| `template_link_escapes` | A link in the source points outside it, directly or through other links, or links loop | Show the user the link; it is refused |
| `tree_entry_refused` | A Git template holds an unsupported entry: a submodule, a link target that is not UTF-8, or an occupied link path. A store refusal of a path also reports this code: see `tree_entry_refused` in [`recovery-store.md`](recovery-store.md) | Show the user the entry the error names |
| `template_kind_missing` | Neither a manifest nor `--kind` says what it makes | Pass `--kind hub` or `--kind node` |
| `template_digest_mismatch` | The tree's digest, or a registered name's, is not the one `--digest` named | Do not register it; the source is not what was shared. For a registered name whose source has moved on, `--refresh` reads it again |
| `template_revision_differs` | A registered Git template is pinned to another commit than `--revision` | `constellation template add <name> <source> --revision <commit> --refresh` with the user's yes |
| `template_source_missing` | The named source is not a directory | Check the path the error names; register a directory that exists |
| `template_source_relative` | A relative source has no current directory to read it against | Pass an absolute directory |
| `template_subdir_invalid` | `--subdir` names no directory inside the source | Pass a `--subdir` inside the source |
| `template_revision_invalid` | `--revision` is not a full commit id | Pass the full commit id |
| `template_kind_conflict` | `--kind` disagrees with the template manifest's kind | Omit `--kind`, or pass the kind the manifest declares |
| `template_manifest_invalid` | The source's `constellation-template.toml` is not valid | Show the user the detail the error names; the template's publisher must fix the manifest |
| `template_builtin` | A built-in template cannot be removed | Nothing to do |
| `template_not_found` | No registered template has that name | `constellation template list`, then use a listed name |

## Legacy template source

If `constellation template show <name> --check-source` returns `template_source_invalid`, the saved Git address contains credentials. The check stops before staging or fetching. Use a Git credential helper or SSH agent. Obtain a clean address from the publisher or the user without reading back the saved address. Keep the `git+` prefix and any SSH user name.

Register the clean address with `constellation template add <new-name> <clean-address> --kind <hub|node>`. Preserve any `--subdir` and `--revision` supplied by the user. Retry with `constellation template show <new-name> --check-source`. Leave the original registration in place unless the user approves removal.

`remote_credentials` also comes from `hub init` or `node init` when neither `--remote` nor the Hub manifest holds a credential. The registered template that `init` lays down (named by `--template`, or recorded on the workspace for a rerun) has a Git source that still holds credentials. A source recorded before `template add` refused credentials keeps them. Init refuses before it changes anything.

Use the name from the failed command or workspace record. Never retrieve the saved address through the CLI, MCP or registry. Older versions can print credentials. Use the same clean address and authentication guidance above.

- **New workspace.** Register the clean address under a name no template holds, then run the same `init` with that name:
  `constellation template add <new-name> <clean-address> --kind <hub|node>`, then `constellation hub init <name> --template <new-name>` (or `constellation node init <name> --hub <hub> --template <new-name>`). Leave the legacy registration as it is. Remove it with `constellation template remove <legacy-name> --confirm` only with the user's yes.
- **Existing workspace.** A rerun resumes the template the workspace was started from, so `--template <new-name>` gets `template_differs`. Registering the clean address under the same name gets `template_source_differs`, and `--refresh` does not replace the recorded source. With the user's yes:
  1. `constellation template remove <legacy-name> --confirm`. Workspaces made from it are untouched.
  2. `constellation template add <legacy-name> <clean-address> --kind <hub|node>`, with the same `--subdir` and `--revision` as the original registration if it had them. Ask the user for those values; do not read them from the registry.
  3. Run the same `init` again, without `--template` or with the name the workspace was started from.
