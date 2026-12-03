from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from seat import is_unused_tmp_directory


class FixtureOutputTest(unittest.TestCase):
    def test_new_and_empty_directories_only_under_tmp(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            root = Path(directory)
            self.assertTrue(is_unused_tmp_directory(root))
            self.assertTrue(is_unused_tmp_directory(root / "new" / "nested"))
            (root / "outside").symlink_to("/usr")
            self.assertFalse(is_unused_tmp_directory(root / "outside/new"))
            self.assertFalse(is_unused_tmp_directory(root))
            self.assertFalse(is_unused_tmp_directory(Path("/tmp")))

    def test_file_at_or_above_output_gets_usage_error_before_fixtures_start(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            out = Path(directory) / "evidence"
            out.write_bytes(b"keep")
            for name in (
                "cosmetic_rules",
                "automation_certificate",
                "site_connection",
                "ca_trust",
                "ca_ui",
            ):
                script = Path(__file__).with_name(f"{name}_check.py")
                for destination in (out, out / "nested" / "run"):
                    with self.subTest(runner=name, destination=destination):
                        result = subprocess.run(
                            [sys.executable, script, destination],
                            capture_output=True,
                            text=True,
                            timeout=10,
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertIn(
                            "new or empty directory under /tmp", result.stderr
                        )
                        self.assertEqual(out.read_bytes(), b"keep")
