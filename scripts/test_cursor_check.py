import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name("cursor_check.py")


class CursorCaptureTest(unittest.TestCase):
    def test_cli_help_and_usage_errors_do_not_create_a_display(self):
        with tempfile.TemporaryDirectory() as tmp:
            for args, status in [
                (["--help"], 0),
                ([], 2),
                (["out", "browser", "extra"], 2),
            ]:
                with self.subTest(args=args):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, *args],
                        cwd=tmp,
                        env={**os.environ, "HOME": tmp, "PATH": tmp},
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, status, result.stderr)
                    self.assertIn(
                        "usage:", result.stdout if status == 0 else result.stderr
                    )
                    self.assertEqual(list(Path(tmp).iterdir()), [])

    def test_invalid_browser_preserves_previous_captures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "captures"
            out.mkdir()
            previous = {
                f"{name}-hover.png": name.encode()
                for name in ("link", "field", "sidebar")
            }
            for name, data in previous.items():
                (out / name).write_bytes(data)
            browser = root / "browser"
            for exists in (False, True):
                with self.subTest(exists=exists):
                    if exists:
                        browser.touch(mode=0o600)
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, browser],
                        env={**os.environ, "HOME": tmp, "PATH": tmp},
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn(f"not executable: {browser}", result.stderr)
                    self.assertEqual(
                        {p.name: p.read_bytes() for p in out.iterdir()}, previous
                    )

    def test_blank_display_does_not_produce_hover_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "idle"
            app.write_text(f"#!{sys.executable}\nimport time\ntime.sleep(45)\n")
            app.chmod(0o700)
            out = root / "run"
            out.mkdir()
            for name in ("link", "field", "sidebar"):
                (out / f"{name}-hover.png").write_bytes(b"previous capture")
            unrelated = out / "other-hover.png"
            unrelated.write_bytes(b"unrelated evidence")
            result = subprocess.run(
                [sys.executable, SCRIPT, out, app],
                env={**os.environ, "HOME": tmp},
                capture_output=True,
                text=True,
                timeout=40,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("input fixture link did not appear", result.stderr)
            self.assertTrue((out / "input-page.png").is_file())
            self.assertEqual(list(out.glob("*-hover.png")), [unrelated])
            self.assertEqual(unrelated.read_bytes(), b"unrelated evidence")
