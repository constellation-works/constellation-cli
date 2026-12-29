# Recovery: tool installs

Codes from `tool` commands.

## Tool installs

Each download uses a new private `tools/<tool>/.incoming-<id>/` directory.
Constellation unpacks Orbit into `<version>.partial` there, checks the staged
version and writes the receipt before publishing the version directory.

Constellation tries to remove the attempt directory even on failure.
If unpacking and cleanup both fail, the CLI reports the unpacking error.
If publication succeeds but cleanup fails, it reports the cleanup error.
After interrupted or failed cleanup, a later install uses a new directory
and lists the old one under `kept`. Inspect retained paths with the user
before moving or removing anything.

For `tool uninstall`, preview with `--dry-run`. With the user's approval,
`--confirm` removes the managed command and its completion scripts, checks
each version against its full receipt and clears the registry row.

Review `kept` paths with the user. Legacy receipts, altered or unreadable versions
and abandoned attempts can leave files behind. If removal fails after
unlinking, a confirmed retry uses the marker to resume and checks each
version again. A partial version may remain for manual inspection.

| Code | Meaning | Fix |
|---|---|---|
| `tool_not_manageable` (legacy: versions before #268 only) | The older CLI did not install the tool yet. No current recipe returns this code: all four tools — Orbit, Canon, Scribe and Formation — are manageable now | On a current CLI, follow the `tool_external` row when only an external install exists. On an older CLI, use the install command the error names, with the user's yes |
| `tool_external` | Another channel installed the tool. All four tools are manageable now, so this is the refusal for an external-only install of any of them: `tool install` and a named `tool upgrade` refuse with this code, `tool upgrade --all` lists the owner's command and skips it, and `tool uninstall` refuses once no dependency blocks it | Use the owner's command the error names; the CLI leaves it alone. To move to a managed install, remove the external one with its owner's command, then run `constellation tool install <tool>`, with the user's yes |
| `tool_altered` | A managed binary no longer matches its receipt, or the receipt is missing, unreadable or does not parse, so the install counts as altered | With the user's yes, run `constellation tool uninstall <tool> --confirm` (keeping the `--root` the error prints when scoped by `--root` or `CONSTELLATION_ROOT`). Inspect the retained version directory with the user, then reinstall with the same home. If an external installation remains on `PATH` after unlink, `install` refuses with `tool_external` before resolving the version or checking the retained directory: follow the `tool_external` row above first. When no external installation blocks the managed install, selecting the retained version hits `path_occupied` (move the directory aside first, with the user's yes), while another version (named with `--version <v>`, or a different latest release) goes to its own directory and leaves the retained one in place |
| `tool_needed` | Another installed tool needs this one | Uninstall the dependent tool first, or keep this one |
| `tool_not_installed` | `tool upgrade` named a tool that is not installed | `constellation tool install <tool>`, with the user's yes |
| `confirm_required` | The command deletes files | Run the `--dry-run` form, show it, and add `--confirm` only with the user's yes |
| `signature_invalid`, `signature_key_untrusted` | The release's checksum list is not signed by a trusted key | Do not install it by other means; report it to the tool's maintainers |
| `checksum_mismatch`, `checksum_missing` | The download does not match the signed list | Re-run once; if it repeats, report it to the tool's maintainers |
| `version_mismatch`, `archive_without_binary` | The new binary is not the version asked for, or is missing | The version in use is unchanged; report it to the tool's maintainers |
| `release_unresolved`, `download_failed` | The release could not be found or fetched | Check the network, then re-run; `--version <v>` names a release directly |
| `platform_unsupported` | No release is built for this machine | Install the tool by its own channel |
| `archive_unreadable` (Orbit's archive placement only) | The download is not a readable gzip tar archive. Canon, Scribe and Formation publish standalone binaries, which are never unpacked | Nothing was installed and the version in use is unchanged; report it to the tool's maintainers |
| `archive_refused` (Orbit's archive placement only) | An entry would leave its directory, has no usable relative name after normalization (including a directory named `.`), or is not a regular file or directory | The version directory stays unpublished and any active version stays active. Report the archive to the tool's maintainers |
| `archive_too_large` (Orbit's archive placement only) | The archive unpacks to more than the limit | The version directory stays unpublished and any active version stays active. Report the archive to the tool's maintainers |
| `path_occupied` (`tool install`, `tool upgrade` or `tool uninstall`) | A path is occupied or its contents cannot be verified against the receipt | Inspect the named path. If it blocks the version destination, ask the user to move it aside before retrying. For an uninstall refusal, resolve the named path before retrying. An abandoned attempt does not block a new attempt |
| `receipt_invalid` | No current command reports this code. A `receipt.json` that does not parse makes the install altered, reported as `tool_altered` | Follow the `tool_altered` row |
