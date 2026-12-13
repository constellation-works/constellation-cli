import unittest

from hub.inbox import project
from hub.orbit import tasks, Unavailable

NOW = "2026-01-01T00:00:00Z"


class Inbox(unittest.TestCase):
    def test_refresh_and_scope(self):
        registry = {"hub": "host/team"}
        item = dict(id="x", workspace={"selector": "host/team"}, kind="decision_open",
                    refs={"request_id": "q"}, reason="Choose", since=NOW)
        snap = dict(complete=True, observed=NOW, items=[
            item, item, dict(item, workspace={"selector": "host/other"})])
        def refresh():
            return project(registry, {"host/team": snap}, NOW, [], None, [])
        self.assertEqual(len(refresh()["inbox"]), 1)
        self.assertIn("decision show q", refresh()["inbox"][0]["command"])
        snap["complete"] = False
        self.assertTrue(refresh()["inbox"][0]["stale"])
        self.assertEqual(refresh()["gaps"][0]["last_read"], NOW)
        snap.update(complete=True, items=[])
        self.assertEqual(refresh(), {"gaps": [], "inbox": []})

    def test_pages(self):
        def call(tool, args):
            n = args["offset"]
            return dict(tasks=[{"id": n}], truncated=n == 0, total=2)
        self.assertEqual(len(tasks(call, "host/team")), 2)
        with self.assertRaises(Unavailable):
            tasks(lambda *_: dict(tasks=[], total=1, truncated=True), "host/team")
