import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest.mock import patch

from history_import_check import APRIL, MARCH, create_places, ordered_text


def open_fixture_descriptors(path):
    return [fd.name for fd in Path("/proc/self/fd").iterdir() if fd.resolve() == path]


class PlacesFixtureTest(unittest.TestCase):
    def test_panel_evidence_requires_exact_visible_fixture_rows(self):
        april_open = (APRIL, "atlas notes", "birch grove", MARCH)
        both_open = (*april_open, "cedar meadow")
        for expected, visible, matches in (
            (april_open, april_open, True),
            (both_open, both_open, True),
            (april_open, (*april_open, "cedar meadow"), False),
            (both_open, (*both_open, "cedar meadow"), False),
            (both_open, (*april_open[:-1], "cedar meadow", MARCH), False),
            (both_open, (*both_open, "hidden download"), False),
        ):
            text = "\n".join(visible)
            with (
                self.subTest(visible=visible, expected=expected),
                patch("history_import_check.region", return_value=text),
            ):
                self.assertEqual(ordered_text(*expected)(None), (matches, text))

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

    def test_scale_probe_rejects_unusable_binaries_before_seeding_history(self):
        script = Path(__file__).with_name("history_search_scale_check.py")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "proof"
            not_executable = root / "not-executable"
            not_executable.touch(mode=0o600)
            default = root / "unbuilt/debug/browser"
            for binary in (default, not_executable, root):
                with self.subTest(binary=binary):
                    args = [] if binary == default else ["--binary", binary]
                    result = subprocess.run(
                        [sys.executable, script, out, *args],
                        env={**os.environ, "CARGO_TARGET_DIR": str(root / "unbuilt")},
                        capture_output=True,
                        text=True,
                        check=False,
                        timeout=10,
                    )
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn(
                        f"--binary: not an executable file: {binary}", result.stderr
                    )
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
