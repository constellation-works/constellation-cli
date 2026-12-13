import io
import json
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

from hub.bridge import main


class Bridge(unittest.TestCase):
    def test_authorized_parent(self):
        bundle = json.loads(Path("examples/export-import/read.json").read_text())
        sources = bundle.pop("sources")
        requests = bundle.pop("requests")
        out = io.StringIO()
        sent = []

        def next_line():
            if not sent:
                sent.append("config")
                return json.dumps(bundle)
            request = json.loads(out.getvalue().splitlines()[-1])
            tool, args = request["tool"], request["arguments"]
            sent.append(tool)
            if tool == "formation.request.list":
                self.assertEqual(args, {"room": "sample", "waiting": "admiral"})
                return json.dumps(requests)
            source = sources[args["workspace"]]
            if tool == "orbit.attention":
                return json.dumps(source["attention"])
            if tool == "orbit.task.show":
                self.assertEqual(args["field"], "delivery")
                return json.dumps(source["delivery"][args["id"]])
            self.assertEqual(tool, "orbit.task.list")
            if "parent_id" in args:
                tasks = source["children"][args["parent_id"]]
            else:
                tasks = source["epics" if "tag" in args else "chores"]
            return json.dumps(dict(tasks=tasks, total=len(tasks), truncated=False))

        with patch("sys.stdin.readline", side_effect=next_line), redirect_stdout(out):
            main()
        result = json.loads(out.getvalue().splitlines()[-1])
        self.assertEqual(sent.count("orbit.attention"), 3)
        self.assertEqual(len(result["view"]["inbox"]), 5)
        self.assertEqual(result["view"]["epics"][0]["rows"][0]["landed"], 1)
