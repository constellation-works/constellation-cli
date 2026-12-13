import tomllib
import unittest
from pathlib import Path


class Starter(unittest.TestCase):
    def test_no_enrollment(self):
        config = Path("starter/constellation.toml").read_text()
        self.assertEqual(tomllib.loads(config), {"nodes": {}})
