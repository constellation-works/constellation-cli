---
name: constellation-guide
description: Sets up and repairs a Constellation on this machine with the `constellation` CLI, which installs and reports Orbit, Canon, Scribe and Formation under one home directory. Use when the user asks to set up Constellation, install or upgrade one of those four tools through Constellation, check what is installed or missing, follow a `constellation status` next step, or recover from a `constellation` error code. Not for running Orbit tasks or drains (use the orbit skills), Scribe records (use scribe), or Formation shifts (use formation).
---

# Constellation guide

The `constellation` CLI keeps a home directory (`~/.constellation` unless `--root` or `CONSTELLATION_ROOT` names another), installs signed tool releases into it, and computes what is missing each time it is asked. Setup is never remembered: `constellation status` is the one source of what to do next.

## Common path

1. Run `constellation status --json`. It writes nothing and works before `init`.
2. Work through `next` in order, top first; each item is `{command, why}`. Re-run step 1 after each command, because one step can satisfy several.
3. When `next` names `constellation init`, run it. It never edits a shell profile: show the user the `export PATH=...` line it prints and let them add it.
4. When `next` names `constellation tool install <tool>`, run it. Only a release whose checksum list is signed is installed.
5. When `next` names a tool's own first run (`orbit init ...`, `scribe init ...`, `formation init`, `canon setup`), ask the user for each `<placeholder>` before running it. Read [`references/setup.md`](references/setup.md) for the questions.
6. Stop when `next` is empty, or when every item left is the user's to approve (see Rules).

## Rules

- Use `hub add` or `node add` for an existing directory and `template add` for a template source. Use `init` to create a workspace. The MCP tools are `hub_add`, `node_add` and `template_add`. Migrate old `register` calls with the same arguments during the one-release warning period.
- Never run a command from `next` that writes into a provider's settings or a project (`scribe init`, `formation init`, `canon setup`, `orbit workspace init --mcp`) without the user's yes for that command.
- Never choose Orbit's task prefix for the user: `orbit init --task-prefix` is permanent. Ask, and say it cannot be changed.
- `constellation tool uninstall <tool> --confirm` deletes files, and `constellation tool upgrade --all --confirm` replaces binaries: run either only when the user asked for it. Run the `--dry-run` form first and show its result.
- Never remove, move or upgrade a tool another channel installed (npm, Homebrew, cargo). `status` and `tool show` report it as `external`; give the user the owner's command from the error or from `tool show`.
- All four tools publish signed releases. If an older CLI reports `not yet manageable`, offer the command in `next` and let the user choose.
- After `tool upgrade`, show the user the follow-up commands it prints; do not run them unasked.
- Never pass `--confirm` to `constellation plugin install` or `plugin upgrade`: installing a plugin is the user's act. Run it without `--confirm`, show the record and steps it prints, and give the user the `--digest ... --confirm` command. Never enable a plugin or grant it anything in Orbit for the user.
- `constellation catalog add` trusts a publisher to describe plugins: run it only for a catalog the user named. A listing in `catalog list --listed` is not a review of the code.
- Under `--root` or `CONSTELLATION_ROOT`, pass the same root to your own `constellation` commands. Printed `constellation` commands targeting the selected home carry `--root <home>` themselves, whether the flag or the variable named it; run them as printed. Other `next` entries carry no Constellation `--root`: the `export PATH=...` shell-setup line and tool-native entries (a tool's own first run or install), which keep their own syntax.

## Files

- Read [`references/glossary.md`](references/glossary.md) when the user uses a Constellation term (Hub, node, division, template, plugin, catalog) or asks what one means.
- Read [`references/setup.md`](references/setup.md) before asking the user anything during setup.
- Read [`references/recovery.md`](references/recovery.md) when a `constellation` command exits non-zero; match the `code` in its `--json` error.
- Read [`references/recovery-store.md`](references/recovery-store.md) when a home-directory or registry code appears.
- Read [`references/recovery-tool-installs.md`](references/recovery-tool-installs.md) when a `tool` code appears.
- Read [`references/recovery-templates.md`](references/recovery-templates.md) when a template code appears, or when `init` reports `remote_credentials` for a registered template.
