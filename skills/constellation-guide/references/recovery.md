# Recovery

Match the `code` field of the error (`--json` puts it on stderr) to a row, and run the fix. A code not listed here: show the user the error text, which names the path or command involved.

## Contents

- Home directory and registry
- Tool installs
- Programs the CLI runs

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

## Programs the CLI runs

| Code | Meaning | Fix |
|---|---|---|
| `program_missing` | A program the step needs, such as `curl`, is not on `PATH` | Install it, then re-run |
| `program_timed_out` | A program ran past its deadline and was stopped | Re-run; a download has five minutes, anything else thirty seconds |
| `program_output_too_large` | A program printed more than the CLI reads | Show the user the error; the program is misbehaving |
