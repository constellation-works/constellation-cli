"""One pass over explicitly enrolled sources. Cache belongs to the caller."""
from .epics import inventory, rollup
from .inbox import project
from .orbit import Unavailable, attention, read, tasks

FAILURES = (Unavailable, OSError, KeyError, TypeError, ValueError)


def child_record(call, selector, task, reasons):
    child = {key: task[key] for key in ("id", "parent_id", "title", "status")}
    child["reason"] = reasons.get(task["id"])
    if task["status"] == "done":
        try:
            delivery = read(call, "orbit.task.show", workspace=selector,
                            id=task["id"], field="delivery")
            if delivery["task_id"] == task["id"]:
                if delivery["delivery_status"] == "landed":
                    child["landed_commit"] = delivery["landing"]["landed_commit"]
                child["no_change"] = delivery["delivery_status"] == "no_change"
        except FAILURES:
            pass  # Absence of delivery evidence never supplies a landing.
    return child


def collect(registry, designs, observed, call, room=None, waiting=None, previous=None):
    """Use a trusted Orbit callback and an optional Formation waiting-list callback."""
    owners = sorted(set(registry.values()))
    if "hub" not in registry or any(s.count("/") != 1 or not all(s.split("/")) for s in owners):
        raise ValueError("enroll hub and use host/workspace selectors")
    snapshots = {}
    for owner in owners:
        try:
            snapshots[owner] = attention(call, owner)
        except FAILURES:
            old = (previous or {}).get(owner, {})
            snapshots[owner] = dict(old, complete=False, children=[])
    hub = registry["hub"]
    try:
        chores = tasks(call, hub, fields=["id", "title", "status", "crew", "created_at"],
                       status=["proposed", "backlog", "in-progress", "blocked", "review"])
        epics = tasks(call, hub, tag=["epic"], fields=["id", "title"])
    except FAILURES:
        snapshots[hub]["complete"] = False
        chores, epics = [], []
    mapped = {e["id"] for e in epics}
    for owner, snap in snapshots.items():
        if not snap["complete"]:
            continue
        reasons = {i["refs"]["task_id"]: i["reason"] for i in snap["items"]
                   if i["kind"] in {"blocked", "pilot_hold"} and i["workspace"]["selector"] == owner}
        try:
            children = []
            for parent in sorted(mapped & designs.keys()):
                linked = tasks(call, owner, parent_id=parent,
                               fields=["id", "parent_id", "title", "status"])
                children.extend(child_record(call, owner, t, reasons) for t in linked)
            snap["children"] = children
        except FAILURES:
            snap["complete"] = False
    requests = None
    if room and waiting:
        try:
            requests = waiting(room)
            if not isinstance(requests, list):
                requests = None
        except FAILURES:
            requests = None
    result = project(registry, snapshots, observed, chores, room, requests)
    result["epics"] = []
    for epic in epics:
        try:
            revision, markdown = designs[epic["id"]]
            if not revision:
                raise ValueError("missing revision")
            scope = dict(revision=revision, stages=inventory(markdown))
            result["epics"].append(rollup(epic, scope, registry, snapshots))
        except FAILURES:
            result["epics"].append(dict(**epic, revision=None, ready=False, rows=[],
                                        issues=["accepted inventory missing or invalid"]))
    return result, snapshots
