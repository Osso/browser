import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name("session_check.py")
DEBUG = SCRIPT.parents[1] / "target/debug"


class SessionBuildDirectoryTest(unittest.TestCase):
    def run_case(self, root, env):
        return subprocess.run(
            [sys.executable, SCRIPT, root / "out", "--case", "certificates"],
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
            timeout=45,
        )

    @unittest.skipUnless(
        (DEBUG / "browser").is_file() and (DEBUG / "examples/vpointer").is_file(),
        "requires debug browser and vpointer",
    )
    def test_default_build_is_found_from_another_working_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, HOME=tmp)
            env.pop("CARGO_TARGET_DIR", None)
            result = self.run_case(root, env)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertEqual(
                json.loads((root / "out/results.json").read_text())["certificates"][
                    "result"
                ],
                "pass",
            )

    def test_custom_build_directory_is_respected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = self.run_case(
                root, dict(os.environ, HOME=tmp, CARGO_TARGET_DIR="custom-build")
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(
                f"build browser and vpointer in {root}/custom-build/debug",
                result.stderr,
            )
            self.assertFalse((root / "out").exists())
