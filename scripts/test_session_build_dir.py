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
    def run_case(self, root, env, *extra_args):
        return subprocess.run(
            [
                sys.executable,
                SCRIPT,
                root / "out",
                "--case",
                "certificates",
                *extra_args,
            ],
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
    def test_default_build_runs_a_repeated_case_once_from_another_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = os.environ.copy()
            env.pop("CARGO_TARGET_DIR", None)
            result = self.run_case(root, env, "--case", "certificates")
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertEqual(result.stdout.count("certificates: {"), 1)
            self.assertEqual(
                json.loads((root / "out/results.json").read_text())["certificates"][
                    "result"
                ],
                "pass",
            )

    def test_case_setup_error_replaces_stale_success_and_runs_next_case(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            debug = root / "build/debug"
            (debug / "examples").mkdir(parents=True)
            for tool in (debug / "browser", debug / "examples/vpointer"):
                tool.symlink_to(sys.executable)
            out = root / "out"
            out.mkdir()
            cases = ("certificates", "restore")
            for name in cases:
                (out / name).write_bytes(b"keep")
            report = out / "results.json"
            report.write_text(json.dumps({name: {"result": "pass"} for name in cases}))
            result = subprocess.run(
                [sys.executable, SCRIPT, out, "--case", cases[0], "--case", cases[1]],
                env={**os.environ, "CARGO_TARGET_DIR": str(debug.parent)},
                capture_output=True,
                text=True,
                timeout=5,
            )
            self.assertEqual(result.returncode, 1, result.stderr)
            recorded = json.loads(report.read_bytes())
            self.assertEqual(list(recorded), list(cases))
            for name in cases:
                self.assertIn(str(out / name), recorded[name]["error"])
                self.assertNotIn("result", recorded[name])
                self.assertEqual((out / name).read_bytes(), b"keep")

    def test_custom_build_directory_is_respected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = self.run_case(
                root, dict(os.environ, CARGO_TARGET_DIR="custom-build")
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(
                f"build browser and vpointer in {root}/custom-build/debug",
                result.stderr,
            )
            self.assertFalse((root / "out").exists())
