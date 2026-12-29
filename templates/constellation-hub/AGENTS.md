# {{name}} — agent guide

{{name}} is a Constellation Hub: a workspace that coordinates other workspaces, its nodes. {{description}}

Read [INDEX.md](INDEX.md) first. It lists the nodes and where each one lives. Each node is its own repository under `codebases/`, with its own agent guide, never part of this one.

## Where the rules live

- `docs/domain/`: the rules every agent working here follows, starting with the [glossary](docs/domain/glossary.md).
- `docs/runbooks/`: one file per operating procedure.
- `docs/design/`: one folder per feature being designed.

## Where files go

- `artifacts/`: finished results worth keeping, and proposals put to the Hub's owner for a decision; see [artifacts/README.md](artifacts/README.md) for the folder layout and naming rule. Tracked in Git, so no secrets.
- `tmp/`: drafts, logs and build output. Ignored by Git. Delete yours when the work is done.
- `worktrees/<task>/`: one Git worktree per piece of work, so two agents never share a checkout. Ignored by Git. Remove yours once the work has landed.

Nothing that matters may exist only in `tmp/` or `worktrees/`.

## Identity

`constellation.toml` holds this Hub's Constellation id and the list of its nodes. It is written by the `constellation` command: change it with `constellation hub update` and `constellation node`, not by hand.
