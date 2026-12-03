import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("scale_check.py").resolve()
TARGET = SCRIPT.parents[1] / "target"
BROWSER = TARGET / "release/browser"


@unittest.skipUnless(BROWSER.is_file(), "requires the release browser")
class ScaleProcessTest(unittest.TestCase):
    def test_named_browser_must_match_the_running_executable(self):
        with tempfile.TemporaryDirectory(dir=TARGET) as directory:
            root = Path(directory)
            env = {
                **os.environ,
                "PATH": str(root) + os.pathsep + os.environ["PATH"],
                "HOME": directory,
            }
            alias = root / "scale-browser"
            alias.symlink_to(BROWSER)
            launcher = root / "other-launcher"
            launcher.write_text(
                f'#!{sys.executable}\nimport os\nos.execl({str(BROWSER)!r}, "browser")\n'
            )
            launcher.chmod(0o700)
            for executable in (alias, launcher):
                with self.subTest(executable=executable.name):
                    result = subprocess.run(
                        [
                            sys.executable,
                            SCRIPT,
                            root / (executable.name + "-out"),
                            executable.name,
                        ],
                        env=env,
                        capture_output=True,
                        text=True,
                        timeout=60,
                    )
                    if executable == alias:
                        self.assertEqual(
                            result.returncode, 0, result.stderr + result.stdout
                        )
                        self.assertIn(
                            "PASS app exits after close-window", result.stdout
                        )
                    else:
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn(
                            f"no running process matches {launcher}", result.stderr
                        )
