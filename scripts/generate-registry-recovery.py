#!/usr/bin/env python3
"""Render the guide's registry recovery table from the store fixture report.

The registry_recovery_fixture_report_matches_bundled_sqlite test in make test
compares the checked-in report with fresh fixture observations. Run this
script after updating the report. make docs-check verifies the generated block.
"""

import argparse
import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "crates/constellation-store/src/tests/fixtures/registry-recovery.json"
REFERENCE = ROOT / "skills/constellation-guide/references/recovery-store.md"
BEGIN = "<!-- BEGIN GENERATED REGISTRY RECOVERY -->"
END = "<!-- END GENERATED REGISTRY RECOVERY -->"

JOURNAL = {"clean_persist": "Clean `PERSIST` residue", "hot_rollback": "Hot rollback journal"}
READ_OUTCOME = {
    "current_format": "Reads current format",
    "store_wal_unavailable": "`store_wal_unavailable`",
    "store_sqlite_error": "`store_sqlite_error`",
}
REPLAY = {"not_needed": "No", "replayed": "Yes"}
SIDECAR = {"missing": "missing", "empty": "0 bytes", "nonempty": "nonempty"}


def sidecars(state):
    """Render WAL and SHM in the order named by the column headers."""
    return f"{SIDECAR[state['wal']]} / {SIDECAR[state['shm']]}"


def render(rows):
    lines = [
        "| Initial journal | Initial WAL / SHM | Strict read | Read before write |"
        " Rollback replay on `user_version` | WAL / SHM after query closes | WAL / SHM after `init` |",
        "|---|---|---|---|---|---|---|",
    ]
    for row in rows:
        cells = [
            JOURNAL[row["journal"]],
            sidecars(row["initial"]),
            READ_OUTCOME[row["strict_read"]],
            READ_OUTCOME[row["read_before_write"]],
            REPLAY[row["rollback_replay"]],
            sidecars(row["after_query"]),
            sidecars(row["after_recovery"]),
        ]
        lines.append("| " + " | ".join(cells) + " |")
    return "\n\n" + "\n".join(lines) + "\n\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the generated block differs")
    args = parser.parse_args()

    reference = REFERENCE.read_text(encoding="utf-8")
    before, _, rest = reference.partition(BEGIN)
    current, end, after = rest.partition(END)
    if reference.count(BEGIN) != 1 or reference.count(END) != 1 or not end:
        raise SystemExit(
            f"Expected one ordered pair of generated recovery markers in {REFERENCE.relative_to(ROOT)}."
        )

    rows = json.loads(REPORT.read_text(encoding="utf-8"))
    expected = render(rows)
    if args.check:
        if current != expected:
            raise SystemExit(
                "The registry recovery table is stale. Run python3 scripts/generate-registry-recovery.py."
            )
    elif current != expected:
        REFERENCE.write_text(before + BEGIN + expected + END + after, encoding="utf-8")


if __name__ == "__main__":
    main()
