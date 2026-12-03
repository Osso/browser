import subprocess
import sys
import unittest
from queue import Queue
from types import SimpleNamespace

from hard_reload_check import expect


class ReloadEvidenceTest(unittest.TestCase):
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
