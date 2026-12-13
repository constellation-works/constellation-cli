"""Compare accepted design stages with owner records, never with inferred progress."""
from collections import defaultdict


def inventory(markdown):
    import yaml

    lines = markdown.splitlines()
    if not lines or lines[0] != "---":
        raise ValueError("missing design frontmatter")
    try:
        data = yaml.safe_load("\n".join(lines[1:lines.index("---", 1)]))
    except yaml.YAMLError as exc:
        raise ValueError("invalid frontmatter") from exc
    if data["status"] != "Accepted" or not data.get("delivery"):
        raise ValueError("expected an accepted design with delivery scope")
    stages = {}
    for entry in data["delivery"]:
        stage, owners = entry["id"], entry["workspaces"]
        if (not isinstance(stage, str) or not stage or stage in stages or
                not isinstance(owners, list) or not owners or len(set(owners)) != len(owners)):
            raise ValueError("invalid or duplicate delivery scope")
        stages[stage] = owners
    return stages


def rollup(epic, design, registry, snapshots):
    groups = defaultdict(dict)
    issues, rows = [], []
    expected = {}
    for stage, names in design["stages"].items():
        for name in names:
            owner = registry.get(name)
            expected.setdefault((stage, owner or name), name)
    for owner in sorted(set(registry.values())):
        snap = snapshots.get(owner, {})
        if not snap.get("complete"):
            issues.append(f"{owner} unknown")
            continue
        for child in snap["children"]:
            if child["parent_id"] != epic["id"]:
                continue
            # The pilot uses a leading stage ID and middle dot on linked child titles.
            stage, separator, _ = child["title"].partition(" · ")
            if not separator or (stage, owner) not in expected:
                issues.append(f'{child["id"]} unmapped stage')
                continue
            group = groups[stage, owner]
            if child["id"] in group and group[child["id"]] != child:
                issues.append(f'{child["id"]} conflicting observations')
            group[child["id"]] = child
    for (stage, owner), name in expected.items():
        children = list(groups[stage, owner].values())
        unknown = name not in registry or not snapshots.get(owner, {}).get("complete")
        done = sum(t["status"] == "done" for t in children)
        landed = sum(bool(t.get("landed_commit")) for t in children)
        stalls = [dict(id=t["id"], reason=t.get("reason") or "reason unavailable")
                  for t in children if t["status"] == "blocked" or t.get("reason")]
        state = "complete"
        if unknown:
            state = "unknown"
        elif not children:
            state = "unfiled"
        elif stalls:
            state = "stalled"
        elif done != len(children):
            state = "open"
        elif any(not t.get("landed_commit") and not t.get("no_change") for t in children):
            state = "delivery unknown"
        rows.append(dict(stage=stage, workspace=name, owner=owner, state=state,
                         children=None if unknown else len(children), done=None if unknown else done,
                         landed=None if unknown else landed, stalls=stalls))
    return dict(id=epic["id"], title=epic["title"], revision=design["revision"],
                rows=rows, issues=issues, ready=bool(rows) and not issues and all(
                    r["state"] == "complete" for r in rows))
