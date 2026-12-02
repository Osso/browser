import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("gpu_check.py")


class ClipCacheTest(unittest.TestCase):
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
                        [sys.executable, SCRIPT, out],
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
