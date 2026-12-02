import tempfile
import unittest
from pathlib import Path

from smoke import check_gtk_linkage


class SmokeLinkageTest(unittest.TestCase):
    def test_uninspectable_binary_fails_with_diagnostic(self):
        with tempfile.TemporaryDirectory() as directory:
            missing = Path(directory) / "absent-browser"
            result = check_gtk_linkage(missing)
            self.assertFalse(result["ok"])
            self.assertIn("ldd exited", result["seen"])
            self.assertIn(str(missing), result["seen"])

    def test_inspectable_non_gtk_binary_passes(self):
        self.assertTrue(check_gtk_linkage("/usr/bin/true")["ok"])
