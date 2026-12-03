import json
import os
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

import wpe_cli_check as probe


class WpeCliEvidenceTest(unittest.TestCase):
    def test_optimized_probe_rejects_wrong_values_and_missing_browser(self):
        subprocess.run(
            [sys.executable, "-O", __file__, "--controls"], check=True, timeout=10
        )


def check_control(command_name, diagnostic):
    url = None

    def reply(*args):
        nonlocal url
        if args[0] == "niri":
            windows = (
                []
                if command_name == "windows"
                else [{"app_id": "browser", "pid": os.getpid()}]
            )
            return json.dumps(windows)
        command = args[args.index("acceptance") + 1 :]
        if command[0] == "open":
            url = command[1]
        if command == ("get", "url"):
            return url + "wrong-page" if command_name == "url" else url
        if command == ("get", "title"):
            return (
                "Not the WPE CLI fixture"
                if command_name == "title"
                else "WPE CLI fixture"
            )
        if command[0] == "snapshot":
            return "Save"
        if command == ("get", "text", "output"):
            return "private-seat-error"
        return ""

    seat = MagicMock()
    seat.__enter__.return_value.run.side_effect = reply
    with (
        patch.object(probe, "Seat", return_value=seat),
        patch.object(probe, "wait_for_driver"),
        patch.object(probe.os.path, "samefile", return_value=True),
        unittest.TestCase().assertRaisesRegex(AssertionError, diagnostic),
    ):
        probe.check(Path("."))


if __name__ == "__main__":
    if sys.argv[1:] == ["--controls"]:
        check_control("url", "get url:.*wrong-page")
        check_control("title", "get title:.*Not the WPE CLI fixture")
        check_control("output", "get text output:.*private-seat-error")
        check_control("windows", "no browser window")
    else:
        unittest.main()
