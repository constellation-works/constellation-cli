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

`constellation` keeps a home directory, installs Orbit from its signed releases, reports Canon, Scribe and Formation however they were installed, makes and adopts Hubs and their nodes from templates kept as verified snapshots, finds and installs Orbit plugins from catalogs verified by digest, and says what to run next, for a person or an agent through its guide skill and MCP server.
This project is pre-1.0.

## Quick start

Install the packaged binary (recommended for users):

```sh
npm install --global @orbit-tools/constellation
```

This downloads the matching native executable from the GitHub release and
checks its SHA-256 sidecar before installing. The sidecar detects corruption;
it shares the release's trust boundary and is not a signature. This is
separate from Orbit's own releases, which stay signed and are verified by
`constellation tool install orbit`.

Or build from source with Cargo (for contributors working from a checkout).
Prerequisites: a Rust toolchain with Cargo and a checkout of this repository.

```sh
cargo install --path crates/constellation --locked
```

Create the home directory, then ask what is missing.

```sh
constellation init
constellation status
```

Install Orbit and run its own setup (`orbit init`), then make a Hub and a node in it.

```sh
constellation tool install orbit
constellation hub init workshop
constellation node init toolkit --hub workshop
```

## Starting point
Generated from the constellation Rust CLI template, version 57, kind `cli-bare`; [`template.toml`](template.toml) records both.
Its template baseline and kind are recorded in [`template.toml`](template.toml).

## Learn more

- [Documentation index](docs/INDEX.md) for the documentation home.

- [User guide](docs/usage.md) for commands and troubleshooting.
- [Configuration](docs/usage.md#configuration) for flags, environment variables and defaults.
- [Architecture](ARCHITECTURE.md) for the crate layout and dependency rules.
- [Feature board](docs/design/FEATURES.md) for design documents and their delivery stages.
- [Release guide](RELEASING.md) for GitHub and npm distribution.
- [Changelog](CHANGELOG.md) for release history.

## Contributing

See the [contributing guide](CONTRIBUTING.md) for the development gates and test workflow, and [SECURITY.md](SECURITY.md) to report a security problem.

This repository follows the constellation standards vendored in [`docs/standards/`](docs/standards/). Outside the constellation umbrella the standards are plain vendored files that `docs/standards/check.sh` only verifies.

## Licence

This project uses the [MIT License](LICENSE).
