import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from queue import Queue
from types import SimpleNamespace

from hard_reload_check import check, expect


class ReloadEvidenceTest(unittest.TestCase):
    def test_existing_profile_does_not_leave_a_fixture_worker_running(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            profile = out / "data/browser"
            profile.mkdir(parents=True)
            workers = set(threading.enumerate())
            with self.assertRaises(FileExistsError) as caught:
                check(out, out / "unused-browser")
            self.assertEqual(caught.exception.filename, str(profile))
            self.assertFalse(set(threading.enumerate()) - workers)

    def test_optimized_probe_rejects_incorrect_page_reports(self):
        subprocess.run(
            [sys.executable, "-O", __file__, "--check-reports"], check=True, timeout=5
        )


def check_reports():
    seen = Queue()
    server = SimpleNamespace(seen=seen)
    for report, expected_version in (
        (("/second.html", "1", "saved"), 2),
        (("/first.html", "3", "saved"), None),
        (("/second.html", "3", "empty"), None),
    ):
        seen.put(report)
        with unittest.TestCase().assertRaises(AssertionError) as caught:
            expect(server, "/second.html", expected_version, "saved")
        unittest.TestCase().assertIn(repr(report), str(caught.exception))


if __name__ == "__main__":
    if sys.argv[1:] == ["--check-reports"]:
        check_reports()
    else:
        unittest.main()
