<div align="center">
  <h1>
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/assets/compass/compass-wordmark-on-dark.svg">
      <img src="docs/assets/compass/compass-wordmark-on-light.svg" alt="constellation" width="360">
    </picture>
  </h1>
  <p>Set up a machine for Orbit, Canon, Scribe and Formation, guided by an agent.</p>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/version-0.1.0-blue" alt="Version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT licence"></a>
</div>

`constellation` sets up the programs that run AI coding agents on your machine, and the repositories those agents work in. It shows what is missing and which command to run next, to you or to your agent.

This project is pre-1.0. It runs on macOS and on Linux with glibc, on x64 and arm64.

## Quick start

You need Node.js 18 or later, `git` and `curl`. On Linux you also need glibc 2.35 or later, as in Ubuntu 22.04.

```sh
npm install --global @orbit-tools/constellation
```

1. Make the home directory. `init` prints a line that puts its programs on `PATH`: add it to your shell profile and open a new terminal.

   ```sh
   constellation init
   ```

2. Install Orbit, then run its own setup and answer its questions.

   ```sh
   constellation tool install orbit
   orbit init
   ```

3. Make a Hub with one node.

   ```sh
   constellation hub init workshop
   constellation node init toolkit --hub workshop
   ```

4. See what is there and what comes next, at any point.

   ```sh
   constellation status
   ```

The package downloads the program from the GitHub release and installs it only if it matches the SHA-256 inside the package; the [npm guide](npm/README.md) says what that trusts, and how to remove the CLI.

To update, install `@orbit-tools/constellation@latest` the same way and run `constellation init` again. The keys that check Orbit's signature are part of the program, so an update is also how you get a changed key.

<details>
<summary>Build from source</summary>

With a Rust toolchain and a checkout of this repository:

```sh
cargo install --path crates/constellation --locked
```

</details>

## Features

- **One place to look.** `constellation status` shows what is installed, what is missing and the next command, with the reason. It changes nothing.
- **Verified installs.** The CLI checks signed releases of Orbit, Canon, Scribe and Formation before running them. It recognises existing installations and leaves them in their owner's hands.
- **Workspaces from a template.** A Hub is a repository that coordinates other repositories, its nodes. Make new ones or adopt those you have.
- **Plugins you can check.** Orbit plugins come from Git catalogs and are installed only when their content matches the digest you confirm.
- **Made for agents too.** Commands print a structured result as JSON with `--json` — the exception is `completions`, which prints the raw shell script for your shell to load — an MCP server offers the leaf commands as tools, plus deprecated `hub_register`, `node_register` and `template_register` aliases of the `*_add` tools (its `completions` tool returns that script in a `script` field), and a guide skill tells Claude Code and Codex how to use them.

## Learn more

- [Documentation index](docs/INDEX.md) for the documentation home.
- [User guide](docs/usage.md) for commands and troubleshooting.
- [Configuration](docs/usage.md#configuration) for flags, environment variables and defaults.
- [Architecture](ARCHITECTURE.md) for the crate layout and dependency rules.
- [Feature board](docs/design/FEATURES.md) for design documents and their delivery stages.
- [Release guide](RELEASING.md) for GitHub and npm distribution.
- [Changelog](CHANGELOG.md) for release history.
- The four tools: [Orbit](https://github.com/constellation-works/orbit) runs agents' tasks, [Canon](https://github.com/constellation-works/canon) keeps your engineering standards, [Scribe](https://github.com/constellation-works/scribe) records what you ask it to remember, and [Formation](https://github.com/constellation-works/formation) coordinates several agent sessions.

## Contributing

See the [contributing guide](CONTRIBUTING.md) for the development gates and test workflow, and [SECURITY.md](SECURITY.md) to report a security problem.

This repository follows the constellation standards vendored in [`docs/standards/`](docs/standards/).

## Licence

This project uses the [MIT License](LICENSE).
