# Constellation Hub

See which decisions need a person and which parts of a feature still need work.
The Hub reads records owned by other tools. Answers stay with their owners.

## Development

Use Python 3.11 or newer. Run `make check` from this checkout.
This is a source pilot. No installer or published distribution is available.

| Path | Ownership |
| --- | --- |
| `hub/` | Package maintainers own readers and views. |
| `starter/` | Copy once into a separate workspace. The team owns those files. |
| Outside the repository | Native tools own records, credentials and permissions. |

## Try the pilot

From a clean checkout with Python 3.11 or later, run

```sh
python3 -m venv .venv
. .venv/bin/activate
python3 -m pip install -r requirements.txt
make check
python3 -m hub examples/export-import/read.json
python3 -m hub --json examples/export-import/read.json
```

The example uses synthetic records. The commands it prints point to fictional owners.
The exporter needs a format decision. The importer needs a sample file for T3
and has no task for S3. A new chief should be able to identify those owners
and the next steps from the view alone.

## Read from an authorized host

Use `hub.reader.collect(registry, designs, observed, call, room, waiting, previous)`.
The return value is a view and an in-memory cache. The CLI above replays a
bundle offline. For a connected read, a trusted parent can instead start
`python3 -m hub.bridge` and use newline-delimited JSON over private pipes.

1. Send one object with `registry`, `designs`, `observed` (ISO 8601 with timezone)
   and optionally `room` and `previous`. Use the example for the shape.
   The registry uses the `hub` key for the workspace holding epics and chores.
   Map accepted design names to their actual host/workspace selectors.
   Multiple names for the same selector are read once. The parent must verify
   access to each selector, room and design revision before sending anything.
2. Read each `tool` and `arguments` object. Permit only enrolled targets and
   the reads below. Send one decoded JSON response per line. Return
   `{"error":"unavailable"}` on denial or failure. Never retry with elevated
   permissions or execute commands supplied by records.
3. The final object contains `view` and `cache`. Use only the view for display.
   Keep the cache in memory for the next read under the same access scope.
   Discard it on access changes. Do not log private responses.

| Read | Expected response |
| --- | --- |
| orbit.attention | One scoped attention result with counts, hosts and source errors |
| orbit.task.list | A page of tasks with total and truncated fields |
| orbit.task.show | Delivery projection with task ID and recorded landing |
| formation.request.list | JSON array from `formation request list --room ROOM --waiting admiral --json` |

The pilot reads operator chores from open human-crew tasks. It uses a native
parent link and a title beginning with the exact stage ID followed by
` · ` to associate each child. Tags alone never establish coverage. A linked
design task without a stage stays visible as unmapped. Only the caller
supplies accepted design revisions. Missing inventories, partial reads and
unverified landings prevent readiness. A recorded no-change outcome can
satisfy delivery without increasing the landing count.

## Field trial

The tests simulate answering at the owner, a missing host, an unfiled stage,
a stalled child and duplicate reads. They compare input records before and
after and exclude an unregistered source. Before relying on this view, repeat
those cases with disposable native stores and compare their configuration
and revision identifiers. Ask a fresh reader to identify the waiting
decisions, missing work and owners unaided. Compare workspace switches and
manual status entries per feature for a week before and during a trial.
Stop if someone has to transcribe a status the owner already supplies.
