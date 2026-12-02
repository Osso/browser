import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().with_name("gpu_check.py")


class ClipCacheTest(unittest.TestCase):
    def test_help_and_invalid_arguments_do_not_start_the_probe(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for args, expected_code in [
                (["--help"], 0),
                ([], 2),
                (["out", "browser", "extra"], 2),
            ]:
                with self.subTest(args=args):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, *args],
                        cwd=root,
                        env={**os.environ, "PATH": tmp},
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, expected_code, result.stderr)
                    self.assertIn(
                        "usage:", result.stdout if expected_code == 0 else result.stderr
                    )
                    self.assertEqual(list(root.iterdir()), [])

    def test_unusable_browser_fails_before_clip_generation(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "out"
            browser = root / "browser"
            for exists in (False, True):
                with self.subTest(exists=exists):
                    if exists:
                        browser.touch(mode=0o600)
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, browser],
                        env={**os.environ, "PATH": tmp},
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(f"not executable: {browser}", result.stderr)
                    self.assertFalse(out.exists())

    def test_seat_startup_failure_stops_both_fixture_servers(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            clips = out / "clips"
            clips.mkdir()
            for name in ("h264.mp4", "vp9.webm", "av1.webm"):
                (clips / name).touch()
            (out / "app.log").mkdir()  # The seat cannot open its log for writing.
            before = set(threading.enumerate())
            with patch.object(sys, "argv", [str(SCRIPT), tmp, sys.executable]):
                with self.assertRaises(IsADirectoryError) as error:
                    runpy.run_path(str(SCRIPT), run_name="__main__")
            self.assertEqual(Path(error.exception.filename), out / "app.log")
            for worker in set(threading.enumerate()) - before:
                worker.join(timeout=1)
                self.assertFalse(worker.is_alive(), worker.name)

    def test_retry_rebuilds_failed_clip_and_preserves_completed_clip(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "output"
            clips = out / "clips"
            clips.mkdir(parents=True)
            (clips / "h264.mp4").write_bytes(b"existing clip")
            encoder = root / "ffmpeg"
            encoder.write_text(
                f"#!{sys.executable}\n"
                "from pathlib import Path\nimport os, sys\n"
                "clip = Path(sys.argv[-1])\n"
                "if clip.name == os.environ['FAIL_CLIP']:\n"
                "    clip.write_bytes(b'partial')\n    sys.exit(17)\n"
                "clip.write_bytes(b'complete')\n"
            )
            encoder.chmod(0o700)
            for failed, expected in [
                ("vp9.webm", {"h264.mp4": b"existing clip"}),
                ("av1.webm", {"h264.mp4": b"existing clip", "vp9.webm": b"complete"}),
            ]:
                with self.subTest(failed=failed):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, sys.executable],
                        env={
                            **os.environ,
                            "PATH": os.pathsep.join([tmp, os.environ["PATH"]]),
                            "FAIL_CLIP": failed,
                        },
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("exit status 17", result.stderr)
                    self.assertEqual(
                        {p.name: p.read_bytes() for p in clips.iterdir()}, expected
                    )
