"""Project native attention and operator requests without changing their owners."""
from datetime import datetime
from shlex import join

KINDS = ("decision_open", "act_open", "review_waiting", "pilot_hold", "blocked")


def row(owner, kind, title, since, command, observed, stale=False):
    age = None
    if since:
        elapsed = datetime.fromisoformat(observed) - datetime.fromisoformat(since)
        age = max(0, int(elapsed.total_seconds()))
    return dict(owner=owner, kind=kind, title=title, age_seconds=age,
                command=join(command), observed=observed, stale=stale)


def project(registry, snapshots, observed, chores, room, requests):
    rows, gaps = [], []
    for selector in sorted(set(registry.values())):
        snap = snapshots.get(selector, {})
        stale = not snap.get("complete")
        if stale:
            gaps.append(dict(owner=selector, last_read=snap.get("observed")))
        seen = set()
        for item in snap.get("items", []):
            if item["workspace"]["selector"] != selector or item["kind"] not in KINDS:
                continue
            if item["id"] in seen:
                continue
            seen.add(item["id"])
            refs = item["refs"]
            target = (["decision", "show", refs["request_id"]] if refs.get("request_id")
                      else ["task", "show", refs["task_id"]])
            rows.append(row(selector, item["kind"], item["reason"], item["since"],
                            ["orbit", "--workspace", selector, *target], snap["observed"], stale))
    for task in chores:
        if task["crew"] == "human" and task["status"] in {
                "proposed", "backlog", "in-progress", "blocked", "review"}:
            owner = registry["hub"]
            rows.append(row(owner, "chore", task["title"], task["created_at"],
                            ["orbit", "--workspace", owner, "task", "show", task["id"]], observed))
    if room and requests is None:
        gaps.append(dict(owner="formation/" + room, last_read=None))
    for request in requests or []:
        if room and request["state"] == "open" and request["holder_kind"] == "admiral":
            rows.append(row(room, "request", request["ask"], request["opened_at"],
                            ["formation", "request", "show", request["id"], "--room", room], observed))
    return dict(gaps=gaps, inbox=rows)
