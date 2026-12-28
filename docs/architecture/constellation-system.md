---
type: architecture
summary: "The constellation-system library as it is: other programs under a deadline, Git, random bits and the release signature check."
created_date: 2026-12-12
updated_date: 2026-12-28
---

# constellation-system

The [shared rules](../../ARCHITECTURE.md#module-rules) and [dependency table](../../ARCHITECTURE.md#crates) apply to this component.
Why it is shaped this way is in the
[CLI design](../design/0-constellation-cli/2_design.md).

## What it owns

- Running another program to its end: found on the search path the caller
  gives, with a cleared environment that keeps only `PATH` and, for a
  networked call, the proxy and certificate variables; a deadline; a cap
  on what it prints.
- Git through the kit's `cw-git`: the branch, the head, the origin and a
  shallow fetch into a bare
  object store with no template, hooks, submodules or maintenance, read
  back from the objects without a checkout.
- Random bits from the operating system, for ids.
- The release keys compiled in, and the check of a checksum list's
  signature against them, with each key's expiry and revocation.

## Main modules

- [program.rs](../../crates/constellation-system/src/program.rs): `Programs`,
  `Call` and `Reply`.
- [git.rs](../../crates/constellation-system/src/git.rs): `Git`.
- [entropy.rs](../../crates/constellation-system/src/entropy.rs): `random_80`.
- [release/](../../crates/constellation-system/src/release/): `ReleaseKeys` and
  `checksum_for`.
- [error.rs](../../crates/constellation-system/src/error.rs): the crate's
  error codes.

## Dependencies

The kit's `cw-base`, `cw-supervise` (every child process) and `cw-git`;
`getrandom` and `rsa`. It holds no rule of any app, parses no argument and
touches no terminal or file. The complete list is in its
[Cargo manifest](../../crates/constellation-system/Cargo.toml); the table in
[ARCHITECTURE.md](../../ARCHITECTURE.md#crates) is the internal and kit
dependency view.

## Entry points

- `Programs::new(vars).run(&call)`: one program, to its end.
- `Git::new(search_path, vars)`: local queries and bare object fetches.
- `ReleaseKeys::orbit().verify(list_name, list, signature, today)`: the key
  id that signed the list, or a refusal. `canon()`, `scribe()` and
  `formation()` hold the other tools' keys.
- The `test-release-key` feature: trust the test key in `testdata/` beside
  the real ones. Only this workspace's tests turn it on, through a
  dev-dependency.

## `constellation-system`

```
lib.rs               Exports programs, Git, entropy and release checks; imports error, git, program and release.
program.rs           Runs another program to its end under a deadline; imports error.
git.rs               Queries local Git repositories and fetches remote trees as data; imports error.
entropy.rs           Gives random bits from the operating system; imports error.
release/             Checks a release checksum list's signature against the keys compiled in; imports error.
  mod.rs             ReleaseKey, ReleaseKeys, verify, checksum_for
  tests/             the check against Orbit's real v0.60.0 list and a test key
error.rs             Defines the crate's errors and their codes; imports no sibling modules.
```

- A key is code, never data: adding or revoking one is a change to
  `release/mod.rs` and a new binary.
- The crate never decides what to run or why. The core's ports wrap it,
  so every flow runs against fakes in tests.
