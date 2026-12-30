#!/usr/bin/env python3
"""Render the scoped Orbit examples checked by the CLI fixtures in make test."""

import argparse
import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
INVENTORY = ROOT / "crates/constellation/tests/goldens/output/orbit-command-inventory"
FIXTURES = ("workspace", "plugin", "tool")
NOTES = ROOT / "docs/design/0-constellation-cli/references/build-notes.md"
BEGIN = "  <!-- BEGIN GENERATED ORBIT COMMAND INVENTORY -->"
END = "  <!-- END GENERATED ORBIT COMMAND INVENTORY -->"


def read_inventory():
    inventory = {}
    for fixture in FIXTURES:
        path = INVENTORY / f"{fixture}.json"
        rows = json.loads(path.read_text(encoding="utf-8"))
        for surface, row in rows.items():
            if surface in inventory:
                raise SystemExit(f"Duplicate Orbit command inventory row: {surface}")
            inventory[surface] = row
    return inventory


def render(inventory):
    lines = [
        "  | CLI output | Role | Root selector | Example |",
        "  |---|---|---|---|",
    ]
    for surface, row in inventory.items():
        selector = row["selector"]
        root = "Bare" if selector == "bare" else f"`{selector}`"
        lines.append(f"  | {surface} | {row['role']} | {root} | `{row['example']}` |")
    return "\n\n" + "\n".join(lines) + "\n\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the generated block differs")
    args = parser.parse_args()

    notes = NOTES.read_text(encoding="utf-8")
    before, _, rest = notes.partition(BEGIN)
    current, end, after = rest.partition(END)
    if notes.count(BEGIN) != 1 or notes.count(END) != 1 or not end:
        raise SystemExit(f"Expected one ordered pair of inventory markers in {NOTES.relative_to(ROOT)}.")

    expected = render(read_inventory())
    if args.check:
        if current != expected:
            raise SystemExit(
                "The scoped Orbit command inventory is stale. "
                "Run make goldens UPDATE=1."
            )
    elif current != expected:
        NOTES.write_text(before + BEGIN + expected + END + after, encoding="utf-8")


if __name__ == "__main__":
    main()
