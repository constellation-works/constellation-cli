"""JSON lines adapter for an authorized parent process. No ambient credentials."""
import json
import sys

from .reader import collect


def exchange(tool, args):
    print(json.dumps({"tool": tool, "arguments": args}), flush=True)
    line = sys.stdin.readline()
    if not line:
        raise EOFError("host disconnected")
    return json.loads(line)


def main():
    config = json.loads(sys.stdin.readline())
    view, cache = collect(
        config["registry"], config["designs"], config["observed"], exchange,
        config.get("room"),
        lambda room: exchange("formation.request.list", {"room": room, "waiting": "admiral"}),
        config.get("previous"),
    )
    print(json.dumps({"view": view, "cache": cache}))


if __name__ == "__main__":
    main()
