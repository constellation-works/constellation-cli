# Glossary

Use these terms with these meanings, one term per thing.

| Term | Meaning |
|---|---|
| home directory | Where the CLI keeps its registry, managed tools, templates and the guide: `~/.constellation`, or the `--root` / `CONSTELLATION_ROOT` directory |
| registry | `registry.db` in the home directory. The CLI owns it; it can be rebuilt from the workspaces and receipts |
| Hub | A workspace that coordinates other repositories: its own Git repository with an Orbit workspace bound to it |
| node | A repository a Hub lists as one of its parts |
| parent Hub | A Hub registered as a node of another Hub |
| root Hub | A Hub that is no other Hub's node |
| division | A name several Hubs share, used to filter lists; it has no other behaviour |
| tool | One of four programs: Orbit, Canon, Scribe, Formation |
| managed install | A tool binary under `tools/<tool>/<version>/` with a receipt whose digest matches; shown as `managed` |
| external install | A tool binary another channel put on `PATH`; shown as `external (<owner>)` and never touched |
| receipt | `receipt.json` beside a managed binary: version, digest, source address and how it was verified |
| template | A directory tree a new Hub or node starts from, kept as an unchanging snapshot named by its digest |
| plugin | An extension of one of the four tools; today only Orbit plugins exist |
| catalog | A Git repository of plugin descriptions, fetched as data and never run |
