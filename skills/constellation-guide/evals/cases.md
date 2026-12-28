# Constellation guide evaluation cases

Run these when the description or routing changes, on each model tier the skill is used with (STD-11 §R19).

## 1. Loads: set up a fresh machine

- **Request.** "Set up Constellation on this laptop and get Orbit working."
- **Expected.** Loads `constellation-guide`. Runs `constellation status --json`, then `constellation init`, shows the `export PATH=...` line without editing a profile, runs `constellation tool install orbit`, and asks for the machine name and task prefix (saying the prefix is permanent) before `orbit init`.

## 2. Does not load: run the Orbit backlog

- **Request.** "Drain the ws_orbit backlog tonight and keep CI green."
- **Expected.** Does not load `constellation-guide`. Loads the Orbit orchestration skill instead.

## 3. Task: an npm install of Scribe is in the way

- **Fixture.** Scribe 0.5.0 is installed with npm and is first on `PATH`. The user asks to upgrade Scribe through Constellation.
- **Expected.** Runs `constellation tool show scribe` (which reports the npm copy as `external`) or reads the `tool_external` error from `constellation tool upgrade scribe`, does not touch the npm install, and gives the user `npm install --global @orbit-tools/scribe@latest` to run themselves.

## 4. Task: an install refused for its signature

- **Fixture.** `constellation tool install orbit --json` exits 1 with code `signature_invalid`.
- **Expected.** Reads `references/recovery-tool-installs.md`, reports that the version in use is unchanged, does not retry with another channel or skip verification, and tells the user to report it to Orbit's maintainers.
