import copy
import json
import unittest
from pathlib import Path

from hub.__main__ import render, replay


class Pilot(unittest.TestCase):
    def setUp(self):
        self.bundle = json.loads(Path("examples/export-import/read.json").read_text())

    def test_native_answer_and_read_only(self):
        self.bundle["sources"]["outside/hidden"] = {"secret": "never display"}
        before = copy.deepcopy(self.bundle)
        view, cache = replay(self.bundle)
        self.assertEqual(self.bundle, before)
        self.assertNotIn("outside/hidden", cache)
        self.assertEqual({r["kind"] for r in view["inbox"]},
                         {"decision_open", "review_waiting", "pilot_hold", "chore", "request"})
        self.assertTrue(all(r["command"] for r in view["inbox"]))
        self.bundle["sources"]["east/exporter"]["attention"]["items"].clear()
        self.bundle["requests"][0]["state"] = "settled"
        after, _ = replay(self.bundle, cache)
        self.assertEqual(len(after["inbox"]), 3)
        self.assertEqual(len(cache["east/exporter"]["items"]), 1)

    def test_offline(self):
        _, previous = replay(self.bundle)
        del self.bundle["sources"]["west/importer"]
        view, _ = replay(self.bundle, previous)
        self.assertIn("west/importer", render(view).splitlines()[0])
        self.assertEqual(sum(r["stale"] for r in view["inbox"]), 2)
        self.assertEqual(view["epics"][0]["rows"][1]["state"], "unknown")
        self.assertFalse(view["epics"][0]["ready"])

    def test_unfiled_and_stall(self):
        view, _ = replay(self.bundle)
        self.assertIn("T3  Sample file missing", render(view))
        node = self.bundle["sources"]["west/importer"]
        node["attention"]["items"].clear()
        node["children"]["E1"][0]["status"] = "done"
        node["delivery"]["T3"] = dict(task_id="T3", delivery_status="no_change")
        self.bundle["registry"]["alias"] = "west/importer"
        view, _ = replay(self.bundle)
        epic = view["epics"][0]
        self.assertEqual([r["state"] for r in epic["rows"]], ["complete", "complete", "unfiled"])
        self.assertFalse(epic["ready"])
        self.assertEqual(sum(r["children"] for r in epic["rows"]), 2)

    def test_missing_data(self):
        self.bundle["sources"]["east/exporter"]["attention"]["counts"]["truncated"] = True
        self.bundle["designs"].clear()
        del self.bundle["requests"]
        view, _ = replay(self.bundle)
        self.assertEqual(len(view["gaps"]), 2)
        self.assertFalse(view["epics"][0]["ready"])
