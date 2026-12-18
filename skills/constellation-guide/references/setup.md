# Setup questions

Ask the user these questions when `constellation status --json` lists the step that needs the answer, one step at a time. Put each answer into the command shown, then run it only with the user's yes.

## The home directory

1. Ask whether the default home, `~/.constellation`, is right. If the user names another directory, pass `--root <dir>` to every command.
2. Run `constellation init`. Under `--root`, the guide skill is linked only where `--skill-dir <dir>` says; ask which skills folder to use.
3. Show the user the `export PATH=...` line `init` printed, and ask them to add it to their shell profile. Do not edit the profile yourself.

## Orbit's first run

`next` gives `orbit init --non-interactive --machine-name <name> --task-prefix <ABC>`.

1. Ask for the machine name: a short name for this computer, such as `ada-laptop`.
2. Ask for the task prefix: the capital letters that start every task id, such as `WRK`. Say that it can never be changed.
3. Run the command with both answers.

## Scribe's first run

`next` gives `scribe init --provider <p> --target <project>`.

1. Ask which agent the user works with, and use the provider name `scribe init --help` lists for it, such as `claude-code`.
2. Ask for the project directory Scribe should record. Say that the command adds hooks to that project's provider settings.

## Formation and Canon

- `formation init` merges hooks into the provider settings: ask before running it.
- `canon setup` writes a skill into the provider folders: ask before running it.

## Tools this CLI cannot install yet

A tool shown as `not yet manageable` is not installed by this CLI yet; that says what this CLI supports, not whether an upstream release is signed. Ask whether the user wants it at all; if so, the command in `next` installs it with npm, and `status` then reports it as `external (npm)`.
