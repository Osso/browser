import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

from history_import_check import create_places


def open_fixture_descriptors(path):
    return [fd.name for fd in Path("/proc/self/fd").iterdir() if fd.resolve() == path]


class PlacesFixtureTest(unittest.TestCase):
    def test_unusable_tools_leave_the_fixture_directory_unused(self):
        script = Path(__file__).with_name("history_import_check.py")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            out = root / "proof"
            no_exec = root / "not-executable"
            no_exec.touch(mode=0o600)
            for option, other in (
                ("--binary", "--importer"),
                ("--importer", "--binary"),
            ):
                for invalid in (root / "missing", no_exec, root):
                    with self.subTest(option=option, invalid=invalid):
                        result = subprocess.run(
                            [
                                sys.executable,
                                script,
                                out,
                                other,
                                sys.executable,
                                option,
                                invalid,
                            ],
                            capture_output=True,
                            text=True,
                            timeout=5,
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertIn(
                            f"{option}: not an executable file: {invalid}",
                            result.stderr,
                        )
                        self.assertFalse(out.exists())
            result = subprocess.run(
                [sys.executable, script, out],
                env={**os.environ, "CARGO_TARGET_DIR": str(root / "unbuilt")},
                capture_output=True,
                text=True,
                timeout=5,
            )
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("not an executable file", result.stderr)
            self.assertFalse(out.exists())

    def test_closes_the_places_file_on_success_and_schema_error(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "places.sqlite"
            create_places(path)
            self.assertEqual(open_fixture_descriptors(path), [])
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(
                    db.execute("SELECT count(*) FROM moz_historyvisits").fetchone(),
                    (4,),
                )
            with self.assertRaisesRegex(sqlite3.OperationalError, "already exists"):
                create_places(path)
            self.assertEqual(open_fixture_descriptors(path), [])
