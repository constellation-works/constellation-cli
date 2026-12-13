<div align="center">
  <h1>constellation</h1>
  <p>A Rust command-line app starter.</p>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/version-0.1.0-blue" alt="Version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT licence"></a>
</div>

A Rust command-line app for [what it helps you do].
This project is pre-1.0.

## Quick start

Prerequisites: a Rust toolchain with Cargo and a checkout of this repository.

```sh
cargo install --path crates/constellation --locked
```

See where it keeps its data, and the store's format once one exists.

```sh
constellation status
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
- [Changelog](CHANGELOG.md) for release history.

## Contributing

See the [contributing guide](CONTRIBUTING.md) for the development gates and test workflow, and [SECURITY.md](SECURITY.md) to report a security problem.

This repository follows the constellation standards vendored in [`docs/standards/`](docs/standards/). Outside the constellation umbrella the standards are plain vendored files that `docs/standards/check.sh` only verifies.

## Licence

This project uses the [MIT License](LICENSE).
