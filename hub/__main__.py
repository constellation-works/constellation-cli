"""Render a portable read fixture with the same collector as a connected host."""
import argparse
import json
import sys
from pathlib import Path

from .reader import collect


def replay(bundle, previous=None):
    def call(tool, args):
        source = bundle["sources"][args["workspace"]]
        if tool == "orbit.attention":
            return source["attention"]
        if tool == "orbit.task.show":
            return source["delivery"][args["id"]]
        if tool != "orbit.task.list":
            raise ValueError("unexpected tool")
        if "parent_id" in args:
            items = source["children"][args["parent_id"]]
        else:
            items = source["epics" if "tag" in args else "chores"]
        start = args["offset"]
        end = start + args["limit"]
        return dict(tasks=items[start:end], total=len(items), truncated=end < len(items))

    return collect(bundle["registry"], bundle["designs"], bundle["observed"], call,
                   bundle.get("room"), lambda room: bundle["requests"], previous)


def render(view):
    lines = []
    for gap in view["gaps"]:
        lines.append(f'UNKNOWN  {gap["owner"]}  last read {gap["last_read"] or "never"}')
    rows = view["inbox"]
    lines.append(f'INBOX  {sum(not r["stale"] for r in rows)} waiting')
    for row in rows:
        age = "age unknown" if row["age_seconds"] is None else f'{row["age_seconds"] // 60}m'
        prefix = f'STALE {row["observed"]}  ' if row["stale"] else ""
        lines.append(f'{prefix}{row["kind"]}  {row["title"]}  {row["owner"]}  {age}')
        lines.append("  " + row["command"])
    for epic in view["epics"]:
        state = "ready for review" if epic["ready"] else "not ready"
        lines.append(f'EPIC  {epic["id"]}  {epic["title"]}  {epic["revision"] or "?"}  {state}')
        for row in epic["rows"]:
            counts = "" if row["children"] is None else (
                f'  {row["done"]}/{row["children"]} done  {row["landed"]} landed')
            lines.append(f'  {row["stage"]}  {row["workspace"]}  {row["state"]}{counts}')
            for stall in row["stalls"]:
                lines.append(f'    {stall["id"]}  {stall["reason"]}')
        lines.extend("  " + issue for issue in epic["issues"])
    lines.append("Not tracked  packaging, availability, adoption, health")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description="Show an operator inbox and epic coverage from a read bundle.")
    parser.add_argument("bundle", help="JSON read bundle or - for standard input")
    parser.add_argument("--json", action="store_true", help="print one JSON document")
    args = parser.parse_args()
    try:
        raw = sys.stdin.read() if args.bundle == "-" else Path(args.bundle).read_text()
        view, _ = replay(json.loads(raw))
        print(json.dumps(view) if args.json else render(view))
    except (OSError, ValueError, TypeError, KeyError, AttributeError) as exc:
        parser.error(f"cannot read bundle ({exc})")


if __name__ == "__main__":
    main()
