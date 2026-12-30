"""Select the inexpensive documentation gate only for proven prose changes."""

import os
import re
import subprocess
from pathlib import Path


def git(*args):
    return subprocess.check_output(["git", *args], timeout=30)


def prose(header, filename):
    old_mode, new_mode, old, new, status = header[1:].split()
    if status not in (b"A", b"M", b"D") or {old_mode, new_mode} - {
        b"100644",
        b"000000",
    }:
        return False
    path = filename.decode()
    if not re.fullmatch(
        r"(?:docs/(?:design/[\w./-]+|INDEX|README|development)|wiki/[\w.-]+)\.md", path
    ):
        return False
    for oid in (old, new):
        if oid.strip(b"0"):
            content = git("cat-file", "blob", oid).decode()
            if "\0" in content:
                raise ValueError("binary Markdown")
    return True


def docs_only(event, base, covered):
    if event != "pull_request" and not (event == "push" and covered == "true"):
        return False
    if not re.fullmatch("[0-9a-f]{40}", base) or base == "0" * 40:
        raise ValueError("missing base")
    # A force push or unexpected checkout cannot inherit coverage.
    git("merge-base", "--is-ancestor", base, "HEAD")
    raw = git("diff", "--raw", "-z", "--no-abbrev", "--no-renames", base, "HEAD", "--")
    if not raw:
        return False
    if not raw.endswith(b"\0"):
        raise ValueError("incomplete diff")
    items = raw[:-1].split(b"\0")
    return len(items) % 2 == 0 and all(
        prose(header, path) for header, path in zip(items[::2], items[1::2])
    )


if __name__ == "__main__":
    try:
        event = os.getenv("GITHUB_EVENT_NAME")
        base = os.getenv("BASE", "")
        docs = docs_only(event, base, os.getenv("COVERED"))
    except (ValueError, OSError, subprocess.SubprocessError):
        docs = False
        print("Could not classify the complete diff. Running full CI.")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        print(f"docs={str(docs).lower()}", file=output)
    print(
        "Prose only. Run Linux documentation checks; skip Linux builds and MSRV."
        if docs
        else "Run full Linux checks and MSRV."
    )
