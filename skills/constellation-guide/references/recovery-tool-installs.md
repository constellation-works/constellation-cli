# Recovery: tool installs

Codes from `tool` commands.

## Tool installs

| Code | Meaning | Fix |
|---|---|---|
| `tool_not_manageable` | This CLI does not install the tool yet | Use the install command the error names, with the user's yes |
| `tool_external` | Another channel installed the tool | Use the owner's command the error names; the CLI leaves it alone |
| `tool_altered` | A managed binary no longer matches its receipt, or the receipt is missing, unreadable or does not parse, so the install counts as altered | `constellation tool uninstall <tool> --confirm`, then `constellation tool install <tool>`, with the user's yes |
| `tool_needed` | Another installed tool needs this one | Uninstall the dependent tool first, or keep this one |
| `tool_not_installed` | `tool upgrade` named a tool that is not installed | `constellation tool install <tool>`, with the user's yes |
| `confirm_required` | The command deletes files | Run the `--dry-run` form, show it, and add `--confirm` only with the user's yes |
| `signature_invalid`, `signature_key_untrusted` | The release's checksum list is not signed by a trusted key | Do not install it by other means; report it to the tool's maintainers |
| `checksum_mismatch`, `checksum_missing` | The download does not match the signed list | Re-run once; if it repeats, report it to the tool's maintainers |
| `version_mismatch`, `archive_without_binary` | The new binary is not the version asked for, or is missing | The version in use is unchanged; report it to the tool's maintainers |
| `release_unresolved`, `download_failed` | The release could not be found or fetched | Check the network, then re-run; `--version <v>` names a release directly |
| `platform_unsupported` | No release is built for this machine | Install the tool by its own channel |
| `archive_unreadable` | The download is not a readable gzip tar archive | Nothing was installed and the version in use is unchanged; report it to the tool's maintainers |
| `archive_refused` | An archive entry would leave its directory or is not a regular file or directory; nothing of it was kept | Nothing was installed and the version in use is unchanged; report it to the tool's maintainers |
| `archive_too_large` | The archive unpacks to more than the limit; nothing of it was kept | Nothing was installed and the version in use is unchanged; report it to the tool's maintainers |
| `receipt_invalid` | No current command reports this code. A `receipt.json` that does not parse makes the install altered, reported as `tool_altered` | Follow the `tool_altered` row: `constellation tool uninstall <tool> --confirm`, then `constellation tool install <tool>`, with the user's yes |
