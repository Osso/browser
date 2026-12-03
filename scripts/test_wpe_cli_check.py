import io
import json
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

import wpe_cli_check as probe


class WpeCliEvidenceTest(unittest.TestCase):
    def test_optimized_python_rejects_wrong_title_and_missing_browser(self):
        subprocess.run(
            [sys.executable, "-O", __file__, "--controls"], check=True, timeout=10
        )


def check_control(title, diagnostic):
    url = None

    def reply(*args):
        nonlocal url
        if args[0] == "niri":
            return "[]"
        command = args[args.index("acceptance") + 1 :]
        if command[0] == "open":
            url = command[1]
        if command == ("get", "url"):
            return url
        if command == ("get", "title"):
            return title
        return ""

    seat = MagicMock()
    seat.__enter__.return_value.run.side_effect = reply
    with (
        patch.object(probe, "Seat", return_value=seat),
        patch.object(
            probe,
            "urlopen",
            return_value=io.BytesIO(json.dumps({"value": {"ready": True}}).encode()),
        ),
        unittest.TestCase().assertRaisesRegex(AssertionError, diagnostic),
    ):
        probe.check(Path("."))


if __name__ == "__main__":
    if sys.argv[1:] == ["--controls"]:
        check_control("Wrong page", "get title:.*Wrong page")
        check_control("WPE CLI fixture", "no browser window")
    else:
        unittest.main()
