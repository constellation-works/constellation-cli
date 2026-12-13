---
type: architecture
summary: "The constellation-core library as it is: the apps, their flows and rules, composition and the environment capture."
created_date: 2026-11-25
updated_date: 2026-11-25
---

# constellation-core

The [shared rules](../../ARCHITECTURE.md#module-rules) and [dependency table](../../ARCHITECTURE.md#crates) apply to this component.
Why it is shaped this way is in the feature design docs listed on the
[feature board](../design/FEATURES.md).

## What it owns

- The apps: one per subject a user names on the command line, each a
  `cw_app::App` with its `Command`, `Outcome`, typed `Error`, flows and
  pure rules.
- Composition: the runtime every command runs against (the data
  directory, the store, the clock and the audit log), built from the
  captured environment.
- The one read of the process environment (`capture_env`).
- The re-exports a surface needs, so a surface names only this crate: the
  store's record shapes, the kit's error type, and the `cw-app` types.

## Main modules

- [app/](../../crates/constellation-core/src/app/): one directory per app;
  `status` reports the data directory and the store format.
- [composition.rs](../../crates/constellation-core/src/composition.rs): `start`,
  the `Runtime`, and the data-directory resolution.
- [environment.rs](../../crates/constellation-core/src/environment.rs):
  `capture_env`.

## Dependencies

`constellation-store`, and the kit's `cw-base` (the one error type) and `cw-app`
(the chokepoint, the environment and the audit log). It parses no argument
and touches no terminal; the full list is the table in
[ARCHITECTURE.md](../../ARCHITECTURE.md#crates).

## Entry points

- `capture_env()`: the process environment, once, for `main`.
- `start(env, root)`: the runtime for a surface.
- `app::<app>::exec(runtime, origin, command)`: each app's one entry,
  forwarding to `cw_app::exec`.

## `constellation-core`

```
lib.rs               Exports the apps, runtime, environment and contracts; imports app, composition and environment.
app/                 Defines one app per subject; imports composition.
  status/
    mod.rs           Command, Outcome, Error, exec (forwards to cw_app::exec); StatusApp: cw_app::App (nothing audited)
    show.rs          one flow per command: the data directory and the store format, read-only
environment.rs       Captures the process environment once; imports no sibling modules.
composition.rs       Builds the runtime from the captured environment; imports no sibling modules.
```

- An app's public surface is `Command`, `Outcome`, its typed `Error` and
  `exec(runtime, origin, command) -> Finished<Outcome>`. `exec` is one line:
  it forwards to the kit's chokepoint, `cw_app::exec`, which starts the
  required audit start of a mutating command, runs it if the start succeeds,
  translates its error once and returns the result with
  the pending record. The surface renders the result, then settles the
  record. The app supplies what differs by implementing `cw_app::App` on a
  crate-private marker: its state (the `Store`), whether a command is
  audited, its dispatch (`run`), and its outcome's record id for the audit
  line. Nothing calls `run` but the chokepoint
  (`scripts/check-dependency-direction.sh`). A flow receives the kit's
  `Ctx` over the store, and reads the clock and the actor from it.
- A flow loads from one `store.read()`, decides with the app's pure `rule`,
  and commits in one `store.write(|tx| …)`, re-checking inside the closure
  anything that must be atomic with the write.
- An app may call another only through what its `mod.rs` exports. There is
  no common, shared or util app: code two apps need goes to the lower app.
- Errors: each unit keeps a typed enum for its own matching (the app's
  `Error`, composition's, the store's) and translates it into
  `cw_base::Error` in one `From` impl beside the enum, naming its `Kind` and
  its stable code. `exec` returns that type, whatever the app; `run` returns the app's typed one. An
  app's enum holds its own refusals and one `Store(#[from] cw_base::Error)`
  variant, so a flow uses `?` on a store call with no hand-written
  conversion. What crosses a crate boundary is `cw_base::Error`: every public
  store operation returns it, translated at the store's edge, and a caller
  that needs the store's variant gets it back with `downcast_ref`.
- `composition.rs` builds the runtime from the captured `Env`: the data
  directory is the kit's pure function of it (`--root` > `CONSTELLATION_ROOT` >
  `$HOME/.constellation`). Nothing in the core reads the process environment or
  discovers a root. By default, the core leaves file access to the store for
  its data directory and to the kit for the audit log. Under STD-02 §R47, a
  non-store unit whose subject is other files may keep that access in one
  module of its unit; the module uses root-relative paths, refuses absolute
  paths, `..` and links, takes its root from composition, and reads no
  environment or discovers a root. It carries a module-level `#![expect]`
  whose reason cites §R47 for the clippy file-access ban.
