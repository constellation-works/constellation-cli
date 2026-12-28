---
type: architecture
summary: "The constellation-core library as it is: the apps, their flows and rules, the host and its ports, composition and the environment capture."
created_date: 2026-11-25
updated_date: 2026-12-28
---

# constellation-core

The [shared rules](../../ARCHITECTURE.md#module-rules) and [dependency table](../../ARCHITECTURE.md#crates) apply to this component.
Why it is shaped this way is in the feature design docs listed on the
[feature board](../design/FEATURES.md).

## What it owns

- The apps: one per subject a user names on the command line, each a
  `cw_app::App` with its `Command`, `Outcome`, typed `Error`, flows and
  pure rules.
- The host every command runs against: the registry, the machine (the home
  directory, `PATH`, each tool's and provider's directory, the platform)
  and the ports to everything outside the registry.
- The ports: traits for the file tree, other programs, the release
  signature check, random bits and Git, with the local implementations and,
  behind the `test-support` feature, fakes of each.
- The `next` list: one step type and the order that puts what unblocks the
  most first.
- Composition: the runtime every command runs against (the host, the
  clock and the audit log), built from the captured environment.
- The one read of the process environment (`capture_env`).
- The re-exports a surface needs, so a surface names only this crate: the
  store's record shapes, the kit's error type, and the `cw-app` types.

## Main modules

- [app/](../../crates/constellation-core/src/app/): one directory per app,
  from the lowest: `home` (`init` and the home directory's state), `tool`
  (the four tools, over `home`), `catalog` (the plugin catalogs), `plugin`
  (finding, inspecting and installing plugins, over `catalog` and `tool`),
  `template` (the trees `init` copies), `hub` (Hubs and the workspace engine
  nodes share, over `home`, `template` and `tool`), `node` (workspaces in a
  Hub, over `hub`) and `status`, which merges the parts and steps of `home`,
  `tool`, `plugin` and `hub`.
- [host.rs](../../crates/constellation-core/src/host.rs): `Host`, `Machine`,
  `Ports` and the machine's environment variables (`MACHINE_VARS`).
- [port/](../../crates/constellation-core/src/port/): the port traits and
  their local implementations.
- [fake/](../../crates/constellation-core/src/fake/): fakes of every port, for
  this crate's tests and other crates' (`test-support`).
- [next.rs](../../crates/constellation-core/src/next.rs): `Next`, `Rank`,
  `ordered` and `shell_quote`, which every command a step prints passes its values through.
- [remote.rs](../../crates/constellation-core/src/remote.rs): `git_url`, `check_url`, `has_credentials` and `strip_credentials`, the Git address rules the apps share, pure and crate-private.
- [composition.rs](../../crates/constellation-core/src/composition.rs): `start`,
  the `Runtime`, and the home-directory resolution.
- [environment.rs](../../crates/constellation-core/src/environment.rs):
  `capture_env`.

## Dependencies

`constellation-store` (the registry, the file tree and the record shapes),
`constellation-system` (other programs, Git, random bits, release keys),
and the kit's `cw-base` (the one error type) and `cw-app` (the chokepoint,
the environment and the audit log). It parses no argument
and touches no terminal. The complete list is in its
[Cargo manifest](../../crates/constellation-core/Cargo.toml); the table in
[ARCHITECTURE.md](../../ARCHITECTURE.md#crates) is the internal and kit
dependency view.

## Entry points

- `capture_env()`: the process environment, once, for `main`.
- `start(env, root)`: the runtime for a surface.
- `app::<app>::exec(runtime, origin, command)`: each app's one entry,
  forwarding to `cw_app::exec`.

## `constellation-core`

```
lib.rs               Exports the apps, host, ports and runtime; imports composition, environment and host.
app/                 Defines one app per subject; imports composition, host, next and remote.
  home/
    mod.rs           Command::Init, Outcome, Error, exec; HomeApp (init audited unless a dry run)
    init.rs          init: directories, registry, config, the guide skill and its links; each step reported
    inspect.rs       the home directory's state and its next steps, for status
    skill.rs         the guide skill's files, compiled in
  tool/
    mod.rs           Command, Outcome, the reports, Error, exec; ToolApp; inspect() for status; how hub and plugin address Orbit (the checked root and scope, a call's environment, the printed `orbit [--root <dir>]` command)
    probe.rs         one tool as found: PATH, bin/<tool>, receipts, versions, owners
    install.rs       resolve, download, verify, unpack Orbit's archive or write the standalone binary, run once, receipt, link, record
    upgrade.rs       one tool or --all, a plan unless confirmed
    uninstall.rs     completions, durable version marker, managed link, tools/<tool>, row; after unlink succeeds but tree removal fails, a valid marker alone authorizes the retry even when the row is missing or names another version (a row alone never does), then clears marker; an install or upgrade that fetches a new version clears a leftover marker immediately before placing its tree — unpacking Orbit's archive through a staging directory or writing the standalone Canon, Scribe or Formation binary under .incoming/stage/ and renaming it to the version directory (download and verification failures precede the clearance; placement failures follow it) — and, on the already-current or kept-receipt paths that place no tree, before recording, pruning, or writing completions; never a tool's own data
    rule/            recipes (compiled in), owners of external programs, version parsing
  catalog/
    mod.rs           Command, Outcome, the reports, Error, exec; CatalogApp; inspect() for status
    add.rs           add: fetch as data, check catalog.toml, record; --dry-run checks every entry and digest
    fetch.rs         fetch one or every catalog; fetch_and_record, shared with add, fetches, reads and records one; a failed fetch keeps what was fetched before
    list.rs          list, show and the official catalog's listed directory, from the fetched objects
    remove.rs        remove a third-party catalog not in use, and its fetched data
    data.rs          a catalog read from Git objects at one commit: entries accepted and rejected
    source.rs        a plugin's pinned source fetched into staging/, its plugin root and tree digest
    rule/            the official catalog's address, the addresses allowed (the rules are remote.rs's, re-exported), entry checks
  plugin/
    mod.rs           Command, Outcome, the reports, Error, exec; PluginApp; inspect() for status
    find.rs          search and show (and show --source) from the fetched catalogs
    install.rs       install and upgrade: digest, stage, verify, refuse, hand to the tool, record
    uninstall.rs     the tool's own removal, then the record
    list.rs          the recorded plugins beside what the tool holds
    orbit.rs         orbit plugin list, add, upgrade and remove; never enable, grant or build
    rule/            version choice and compatibility, requested permissions, manifest comparison
  hub/
    mod.rs           Command, Outcome, the reports, Error, exec; HubApp; the engine node shares; inspect() for status
    book.rs          every workspace, Hub, membership, dependency and binding, read once, with lookups
    setup.rs         init and add: the seven converging steps, a dry run, a Hub's nodes restored
    identity.rs      a workspace's id: its own file, the Hub's manifest, the registry, else minted
    orbit.rs         orbit workspace list and init, run in the workspace; Orbit absent or not set up
    file.rs          constellation.toml, the Hub's manifest entries and INDEX.md block, the Formation house file
    update.rs        changed fields, a move, a rename, dependencies and tools, in the registry and the files
    remove.rs        forget the rows and the Hub's manifest entry; files stay
    report.rs        list, show and each workspace's checks and next steps, for status
    rule.rs          cycles, the INDEX.md block, tool steps and their done markers
  node/
    mod.rs           Command, Outcome, exec; NodeApp over the hub engine with the node role
  template/
    mod.rs           Command, Outcome, the reports, Error, exec; TemplateApp; resolve() for setup
    builtin.rs       constellation-hub and constellation-node, compiled in from templates/
    register.rs      read a directory or a pinned Git commit into a read-only snapshot named by its digest
    resolve.rs       a template by name, its snapshot re-hashed at every use; template_corrupt
    report.rs        list and show; whether a source moved on
    remove.rs        forget a registered template and its snapshot when nothing else names it
    rule.rs          sources, reserved names, link escapes, placeholders, what could run later
  status/
    mod.rs           Command, Outcome, Report, Error, exec; StatusApp (nothing audited)
    show.rs          each app's part and steps, merged into one ordered next list
host.rs              Holds the application name, registry, machine and ports; imports next and port.
port/                Declares what the apps need from outside the registry; imports no sibling modules.
  mod.rs             FileTree, Runner, Verifier, Entropy, Repository
  local.rs           the real ports, over the store's tree and constellation-system
fake/                Provides fakes of every port for tests; imports host and port.
next.rs              Defines one step of the `next` list and its order; imports no sibling modules.
remote.rs            Defines the Git address and credential rules; imports no sibling modules.
environment.rs       Captures the process environment once using the application name; imports host.
composition.rs       Builds the runtime from the captured environment and application name; imports host.
```

- An app's public surface is `Command`, `Outcome`, its typed `Error` and
  `exec(runtime, origin, command) -> Finished<Outcome>`. `exec` is one line:
  it forwards to the kit's chokepoint, `cw_app::exec`, which starts the
  required audit start of a mutating command, runs it if the start succeeds,
  translates its error once and returns the result with
  the pending record. The surface renders the result, then settles the
  record. The app supplies what differs by implementing `cw_app::App` on a
  crate-private marker: its state (the `Host`), whether a command is
  audited, its dispatch (`run`), and its outcome's record id for the audit
  line. Nothing calls `run` but the chokepoint
  (`scripts/check-dependency-direction.sh`). A flow receives the kit's
  `Ctx` over the host, and reads the clock and the actor from it.
- A flow reaches anything outside the registry only through the host's
  ports (`host.tree()`, `host.runner()`, `host.verifier()`,
  `host.repository()`, `host.mint_id(now)`), so every flow runs against the
  fakes in tests. The registry stays the concrete `Store` (STD-02 R42):
  tests open a real one in a temporary directory.
- `status` holds no rule of its own subjects: each app exports what it
  reports and the `Next` steps it suggests, and `status` orders the merged
  list by `Rank`. A new subject adds its part to `Report` and one call in
  `show.rs`.
- A flow loads from one `store.read()`, decides with the app's pure `rule`,
  and commits in one `store.write(|tx| …)`, re-checking inside the closure
  anything that must be atomic with the write.
- An app may call another only through what its `mod.rs` exports, never
  through one of its submodules; `scripts/check-dependency-direction.sh`
  fails on a path or a grouped import that names another app's submodule.
  There is no common, shared or util app: code two apps need goes to the lower
  app.
- Errors: each unit keeps a typed enum for its own matching (the app's
  `Error`, composition's, the store's) and translates it into
  `cw_base::Error` in one `From` impl beside the enum, naming its `Kind` and
  its stable code. `exec` returns that type, whatever the app; `run` returns the app's typed one. An
  app's enum holds its own refusals and one `Store(#[from] cw_base::Error)`
  variant, so a flow uses `?` on a store call with no hand-written
  conversion. What crosses a crate boundary is `cw_base::Error`: every public
  store operation returns it, translated at the store's edge, and a caller
  that needs the store's variant gets it back with `downcast_ref`.
- `composition.rs` builds the runtime from the captured `Env`: the home
  directory is the kit's pure function of it (`--root` > `CONSTELLATION_ROOT` >
  `$HOME/.constellation`), and the machine reads only the variables
  `host::MACHINE_VARS` declares. Nothing in the core reads the process
  environment or discovers a root. By default, the core leaves file access to the store for
  its data directory and to the kit for the audit log. Under STD-02 §R47, a
  non-store unit whose subject is other files may keep that access in one
  module of its unit; the module uses root-relative paths, refuses absolute
  paths, `..` and links, takes its root from composition, and reads no
  environment or discovers a root. It carries a module-level `#![expect]`
  whose reason cites §R47 for the clippy file-access ban.
