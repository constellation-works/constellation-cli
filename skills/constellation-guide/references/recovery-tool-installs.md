# Recovery: tool installs

Codes from `tool` commands.

## Tool installs

| Code | Meaning | Fix |
|---|---|---|
| `tool_not_manageable` (legacy: versions before #268 only) | The older CLI did not install the tool yet. No current recipe returns this code: all four tools — Orbit, Canon, Scribe and Formation — are manageable now | On a current CLI, follow the `tool_external` row when only an external install exists. On an older CLI, use the install command the error names, with the user's yes |
| `tool_external` | Another channel installed the tool. All four tools are manageable now, so this is the refusal for an external-only install of any of them: `tool install` and a named `tool upgrade` refuse with this code, `tool upgrade --all` lists the owner's command and skips it, and `tool uninstall` refuses once no dependency blocks it | Use the owner's command the error names; the CLI leaves it alone. To move to a managed install, remove the external one with its owner's command, then run `constellation tool install <tool>`, with the user's yes |
| `tool_altered` | A managed binary no longer matches its receipt, or the receipt is missing, unreadable or does not parse, so the install counts as altered | `constellation tool uninstall <tool> --confirm`, then `constellation tool install <tool>`, with the user's yes |
| `tool_needed` | Another installed tool needs this one | Uninstall the dependent tool first, or keep this one |
| `tool_not_installed` | `tool upgrade` named a tool that is not installed | `constellation tool install <tool>`, with the user's yes |
| `confirm_required` | The command deletes files | Run the `--dry-run` form, show it, and add `--confirm` only with the user's yes |
| `signature_invalid`, `signature_key_untrusted` | The release's checksum list is not signed by a trusted key | Do not install it by other means; report it to the tool's maintainers |
| `checksum_mismatch`, `checksum_missing` | The download does not match the signed list | Re-run once; if it repeats, report it to the tool's maintainers |
| `version_mismatch`, `archive_without_binary` | The new binary is not the version asked for, or is missing | The version in use is unchanged; report it to the tool's maintainers |
| `release_unresolved`, `download_failed` | The release could not be found or fetched | Check the network, then re-run; `--version <v>` names a release directly |
| `platform_unsupported` | No release is built for this machine | Install the tool by its own channel |
| `archive_unreadable` (Orbit's archive placement only) | The download is not a readable gzip tar archive. Canon, Scribe and Formation publish standalone binaries, which are never unpacked | Nothing was installed and the version in use is unchanged; report it to the tool's maintainers |
| `archive_refused` (Orbit's archive placement only) | An archive entry would leave its directory or is not a regular file or directory. Orbit unpacks the archive into a `<version>.partial` sibling of the version directory and publishes the version directory only when every entry is in, so the version directory stays unpublished. The sibling is removed on a best-effort basis: a leftover `<version>.partial` may remain until the next install of that version clears it | Nothing was installed and the version in use stays active; report it to the tool's maintainers |
| `archive_too_large` (Orbit's archive placement only) | The archive unpacks to more than the limit. It unpacks into the same `<version>.partial` sibling, so the version directory stays unpublished; the sibling is removed on a best-effort basis, and a leftover one may remain until the next install of that version clears it | Nothing was installed and the version in use stays active; report it to the tool's maintainers |
| `receipt_invalid` | No current command reports this code. A `receipt.json` that does not parse makes the install altered, reported as `tool_altered` | Follow the `tool_altered` row: `constellation tool uninstall <tool> --confirm`, then `constellation tool install <tool>`, with the user's yes |
