import unittest

from hub.epics import inventory, rollup


class Epics(unittest.TestCase):
    def test_coverage(self):
        child = dict(id="x", parent_id="e", title="S1 · work", status="done")
        snap = dict(complete=True, children=[child, child])
        stages = {"S1": ["one", "alias"]}
        def view():
            return rollup(dict(id="e", title="Export"), dict(stages=stages, revision="r1"),
                          {"one": "h/a", "alias": "h/a"}, {"h/a": snap})
        self.assertEqual(view()["rows"][0]["landed"], 0)
        self.assertFalse(view()["ready"])
        child["landed_commit"] = "a" * 40
        self.assertTrue(view()["ready"])
        self.assertEqual(len(view()["rows"]), 1)
        self.assertEqual(view()["rows"][0]["children"], 1)
        stages["S2"] = ["one"]
        self.assertEqual(view()["rows"][1]["state"], "unfiled")
        self.assertFalse(view()["ready"])
        child.update(status="blocked", reason="quota")
        self.assertEqual(view()["rows"][0]["stalls"][0]["reason"], "quota")
        snap["complete"] = False
        self.assertEqual(view()["rows"][0]["state"], "unknown")
        self.assertFalse(view()["ready"])

    def test_reject_invalid_scope(self):
        for body in ("status: Draft", "status: Accepted\ndelivery: []",
                     "status: Accepted\ndelivery: [{id: a, workspaces: [x]}, {id: a, workspaces: [y]}]"):
            with self.assertRaises(ValueError):
                inventory("---\n" + body + "\n---")
