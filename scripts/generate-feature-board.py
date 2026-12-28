#!/usr/bin/env python3
"""Render the feature board from the single-line entry document fields."""

import argparse
import ast
from datetime import date
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parent.parent
DESIGN = ROOT / "docs" / "design"
ARCHIVE = DESIGN / "_archived"
STAGES = ("idea", "designing", "building", "shipped", "parked")
DESIGN_ID = re.compile(r"DS-(?:0[0-9]|[1-9][0-9]+)")
FOLDER_ID = re.compile(r"(?<![A-Za-z0-9])DS-(?:0[0-9]|[1-9][0-9]+)(?![A-Za-z0-9])", re.IGNORECASE)
PROJECT_ID = "DS-00"


def entry_fields(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0] != "---" or "---" not in lines[1:]:
        raise ValueError(f"{path.name}: missing frontmatter")
    fields = {}
    for line in lines[1:lines.index("---", 1)]:
        match = re.fullmatch(r"(id|owner|next|stage|title):\s*(\S.*)", line)
        if match:
            key, value = match.groups()
            if key in fields:
                raise ValueError(f"{path.parent.name}/{path.name}: repeated {key}")
            value = value.strip()
            if value[0] in {"'", '"'} and value[0] == value[-1]:
                value = value[1:-1]
            fields[key] = value
    for key in ("id", "owner", "next", "stage", "title"):
        if not fields.get(key):
            raise ValueError(f"{path.parent.name}/{path.name}: missing {key}")
    if not DESIGN_ID.fullmatch(fields["id"]):
        raise ValueError(f"{path.parent.name}/{path.name}: malformed id {fields['id']!r}, not DS-nn")
    if fields["stage"] not in STAGES:
        raise ValueError(f"{path.parent.name}/{path.name}: unknown stage {fields['stage']!r}")
    return fields


def entry_document(directory):
    """The entry document of a design folder."""
    path = directory / "1_overview.md"
    if not path.is_file():
        raise ValueError(f"{directory.name}: missing 1_overview.md, the entry document (STD-06 R5)")
    return path


def _without_toml_comment(line):
    """Remove a TOML comment without treating a `#` inside a string as one."""
    quote = None
    escaped = False
    for index, character in enumerate(line):
        if quote == '"':
            if escaped:
                escaped = False
            elif character == "\\":
                escaped = True
            elif character == quote:
                quote = None
        elif quote == "'":
            if character == quote:
                quote = None
        elif character in {'"', "'"}:
            quote = character
        elif character == "#":
            return line[:index]
    return line


def _workspace_name_without_tomllib(text):
    """Read the single-line string key on Python versions before 3.11."""
    table = None
    for line in text.splitlines():
        content = _without_toml_comment(line).strip()
        if content.startswith("[") and content.endswith("]"):
            table = content[1:-1].strip()
            continue
        if table != "workspace":
            continue
        assignment = re.fullmatch(r"name\s*=\s*(.+)", content)
        if assignment is None:
            continue
        value = assignment.group(1)
        if value.startswith("'") and value.endswith("'"):
            name = value[1:-1]
            return name if "'" not in name else None
        try:
            name = ast.literal_eval(value)
        except (SyntaxError, ValueError):
            return None
        return name if isinstance(name, str) else None
    return None


def repository_name():
    """Read the `[workspace] name` from constellation.toml."""
    path = ROOT / "constellation.toml"
    if not path.is_file():
        raise ValueError("constellation.toml: missing, and it names the project design folder (STD-06 R18)")
    text = path.read_text(encoding="utf-8")
    try:
        import tomllib
    except ModuleNotFoundError:
        name = _workspace_name_without_tomllib(text)
    else:
        try:
            workspace = tomllib.loads(text).get("workspace", {})
        except tomllib.TOMLDecodeError as error:
            raise ValueError(f"constellation.toml: invalid TOML: {error}") from error
        name = workspace.get("name") if isinstance(workspace, dict) else None
    if name is None:
        raise ValueError("constellation.toml: no [workspace] name")
    if not isinstance(name, str) or not name:
        raise ValueError("constellation.toml: [workspace] name must be a non-empty string")
    return name


def check_project_folder(directory, design_id):
    """STD-06 R18: `DS-00` and `0-<repository>/` name the same folder, which keeps a vision."""
    numbered = directory.name.startswith("0-")
    if not numbered and design_id != PROJECT_ID:
        return
    project = f"0-{repository_name()}"
    if directory.parent != DESIGN or directory.name != project:
        raise ValueError(f"{directory.name}: the project design folder must be {project}")
    if design_id != PROJECT_ID:
        raise ValueError(f"{directory.name}: the project design must be {PROJECT_ID}, not {design_id}")
    if not (directory / "3_vision.md").is_file():
        raise ValueError(f"{directory.name}: the project design needs 3_vision.md")


def folders(parent):
    if not parent.is_dir():
        return []
    return [
        path for path in sorted(parent.iterdir())
        if path.is_dir() and not path.name.startswith(("_", "."))
    ]


def render():
    features = {stage: [] for stage in STAGES}
    designs = {}
    archived = folders(ARCHIVE)
    for directory in folders(DESIGN) + archived:
        path = entry_document(directory)
        fields = entry_fields(path)
        design_id, link = fields["id"], path.relative_to(DESIGN)
        found = FOLDER_ID.search(directory.name)
        if found:
            raise ValueError(f"{directory.name}: the id {found.group(0).upper()} stays out of the folder's name")
        if design_id in designs:
            other = designs[design_id][0].parent.name
            raise ValueError(f"{directory.name}: id {design_id} is already {other}'s")
        stage = "archived" if directory in archived else fields["stage"]
        designs[design_id] = (link, fields, stage)
        if directory not in archived or design_id == PROJECT_ID:
            check_project_folder(directory, design_id)
        if directory not in archived:
            features[stage].append((link, fields))

    lines = [
        "# Feature board",
        "",
        "Generated by `make feature-board`.",
        "",
    ]
    for stage in STAGES:
        if not features[stage]:
            continue
        lines += [f"## {stage.capitalize()}", "", "| Feature | Owner | Next |", "| --- | --- | --- |"]
        for path, fields in features[stage]:
            title, owner, step = (fields[key].replace("|", r"\|") for key in ("title", "owner", "next"))
            lines.append(f"| [{title}]({path.as_posix()}) | {owner} | {step} |")
        lines.append("")
    lines += ["## By id", "", "| Id | Design | Stage |", "| --- | --- | --- |"]
    for design_id in sorted(designs, key=lambda value: int(value.removeprefix("DS-"))):
        path, fields, stage = designs[design_id]
        title = fields["title"].replace("|", r"\|")
        lines.append(f"| {design_id} | [{title}]({path.as_posix()}) | {stage} |")
    lines.append("")
    return "\n".join(lines)


SUMMARY = "Every feature under docs/design/ by delivery stage, with its owner and next step."


def with_frontmatter(body, created, updated):
    """The board: its frontmatter (STD-09 R15, R29), then the body."""
    return "\n".join(
        [
            "---",
            "type: design",
            f"summary: {SUMMARY}",
            f"created_date: {created}",
            f"updated_date: {updated}",
            "---",
            "",
            body,
        ]
    )


def existing(board):
    """The committed board's body and its two dates, or None."""
    if not board.is_file():
        return None
    text = board.read_text(encoding="utf-8")
    match = re.match(
        r"---\n(?:.*\n)*?created_date: (\S+)\n(?:.*\n)*?updated_date: (\S+)\n(?:.*\n)*?---\n\n",
        text,
    )
    if not match:
        return None
    return text[match.end():], match.group(1), match.group(2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the checked-in board is stale")
    args = parser.parse_args()
    try:
        expected = render()
    except ValueError as error:
        raise SystemExit(error) from error
    board = DESIGN / "FEATURES.md"
    current = existing(board)
    if args.check:
        if current is None or current[0] != expected:
            raise SystemExit("docs/design/FEATURES.md is stale: run make feature-board")
    else:
        today = date.today().isoformat()
        if current is None:
            created, updated = today, today
        else:
            body, created, updated = current
            if body != expected:
                updated = today
        board.write_text(with_frontmatter(expected, created, updated), encoding="utf-8")


if __name__ == "__main__":
    main()
