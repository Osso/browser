import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from perf import cpu_seconds, process_tree

SCRIPT = Path(__file__).with_name("perf.py")


class PerformanceProbeTest(unittest.TestCase):
    def test_process_name_need_not_be_utf8_to_read_cpu_counters(self):
        child_code = (
            "from pathlib import Path; import sys; "
            "Path('/proc/self/comm').write_bytes(b'worker)\\xff'); "
            "print('ready', flush=True); sys.stdin.buffer.read(1)"
        )
        with subprocess.Popen(
            [sys.executable, "-c", child_code],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        ) as child:
            try:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                self.assertEqual(process_tree(child.pid), {child.pid: "worker)\ufffd"})
                self.assertGreaterEqual(cpu_seconds(child.pid), 0)
            finally:
                child.stdin.close()

    def test_invalid_duration_fails_before_creating_seat(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "sample"
            for seconds in ("0", "-0.25", "nan", "inf", "-inf"):
                with self.subTest(seconds=seconds):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, f"--seconds={seconds}"],
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(
                        "--seconds must be finite and greater than zero", result.stderr
                    )
                    self.assertFalse(out.exists())
