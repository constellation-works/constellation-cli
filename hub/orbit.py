"""An authorized host supplies call(tool, arguments) and returns decoded payloads."""
from copy import deepcopy

from .inbox import KINDS


class Unavailable(Exception):
    """A read cannot establish complete coverage."""


def read(call, tool, **params):
    result = call(tool, params)
    if not isinstance(result, dict) or "error" in result or "code" in result:
        raise Unavailable(tool)
    return result


def tasks(call, selector, **filters):
    result = []
    total = None
    while True:
        page = read(call, "orbit.task.list", workspace=selector, limit=100,
                    offset=len(result), **filters)
        if total is None:
            total = page["total"]
        if total != page["total"] or (page["truncated"] and not page["tasks"]):
            raise Unavailable("inconsistent task pages")
        result.extend(page["tasks"])
        if not page["truncated"]:
            if len(result) != total or len({t["id"] for t in result}) != total:
                raise Unavailable("incomplete task pages")
            return result
        if len(result) >= total:
            raise Unavailable("truncated task pages")


def attention(call, selector):
    data = read(call, "orbit.attention", workspace=selector, kind=list(KINDS), limit=500)
    machine, workspace = selector.split("/")
    if data["counts"]["truncated"] or any(
        error["scope"] == "workspace:" + workspace or error["kind"] in KINDS
        for error in data["degraded"]
    ):
        raise Unavailable("partial attention")
    if not any(h["machine_id"] == machine and h["reachability"] == "reachable"
               for h in data["hosts"]):
        raise Unavailable(machine)
    return dict(complete=True, observed=data["generated_at"], items=deepcopy(data["items"]))
