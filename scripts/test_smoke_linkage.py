import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from smoke import check_gtk_linkage


class SmokeLinkageTest(unittest.TestCase):
    def test_uninspectable_binary_fails_with_diagnostic(self):
        with tempfile.TemporaryDirectory() as directory:
            missing = Path(directory) / "absent-browser"
            result = check_gtk_linkage(missing)
            self.assertFalse(result["ok"])
            self.assertIn("ldd exited", result["seen"])
            self.assertIn(str(missing), result["seen"])

    def test_gtk_in_resolved_directory_is_not_a_gtk_dependency(self):
        with tempfile.TemporaryDirectory(prefix="gtk-comparison-") as directory:
            (Path(directory) / "libc.so.6").symlink_to("/usr/lib/libc.so.6")
            with patch.dict(os.environ, {"LD_LIBRARY_PATH": directory}):
                result = check_gtk_linkage("/usr/bin/true")
            self.assertTrue(result["ok"], result["seen"])

    @unittest.skipUnless(
        Path("/usr/lib/libgtk-4.so.1").is_file(), "GTK 4 is not installed"
    )
    def test_actual_gtk_dependency_is_reported(self):
        with patch.dict(os.environ, {"LD_PRELOAD": "/usr/lib/libgtk-4.so.1"}):
            result = check_gtk_linkage("/usr/bin/true")
        self.assertFalse(result["ok"])
        self.assertIn("libgtk-4.so.1", result["seen"])

    def test_inspectable_non_gtk_binary_passes(self):
        self.assertTrue(check_gtk_linkage("/usr/bin/true")["ok"])
