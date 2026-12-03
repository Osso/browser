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

    def test_inaccessible_outputs_get_usage_errors_without_starting_fixtures(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            root = Path(directory)
            loop = root / "loop"
            loop.symlink_to(loop.name)
            locked = root / "locked"
            locked.mkdir(mode=0)
            try:
                destinations = [loop, loop / "run"]
                try:
                    list(locked.iterdir())
                except PermissionError:
                    destinations.extend((locked, locked / "run"))
                for destination in destinations:
                    with self.subTest(destination=destination):
                        result = subprocess.run(
                            [
                                sys.executable,
                                Path(__file__).with_name("ca_ui_check.py"),
                                destination,
                                "--binary",
                                root / "absent-browser",
                            ],
                            capture_output=True,
                            text=True,
                            timeout=5,
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertIn(
                            "new or empty directory under /tmp", result.stderr
                        )
                self.assertEqual(loop.readlink(), Path("loop"))
            finally:
                locked.chmod(0o700)
            self.assertEqual(list(locked.iterdir()), [])

    def test_read_only_directory_rejects_existing_and_nested_output(self):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            root = Path(directory)
            read_only = root / "read-only"
            read_only.mkdir(mode=0o555)
            try:
                try:
                    (read_only / "probe").touch()
                except PermissionError:
                    pass
                else:
                    self.skipTest("current user can write to a mode-0555 directory")
                for out in (read_only, read_only / "nested" / "result"):
                    with self.subTest(out=out):
                        result = subprocess.run(
                            [
                                sys.executable,
                                Path(__file__).with_name("ca_ui_check.py"),
                                out,
                                "--binary",
                                root / "missing-browser",
                            ],
                            capture_output=True,
                            text=True,
                            timeout=5,
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertIn(
                            "new or empty directory under /tmp", result.stderr
                        )
                self.assertEqual(list(read_only.iterdir()), [])
            finally:
                read_only.chmod(0o700)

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
