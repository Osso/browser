import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
from threading import Thread
from pathlib import Path

from perf import cpu_seconds, process_tree, sample_cpu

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

    def test_only_an_exiting_browser_invalidates_the_sample(self):
        for measure_child in (True, False):
            with (
                self.subTest(measure_child=measure_child),
                subprocess.Popen(["sleep", "0.2"]) as child,
            ):
                reaper = Thread(target=child.wait)
                reaper.start()
                try:
                    if measure_child:
                        with self.assertRaisesRegex(
                            RuntimeError, f"process {child.pid} exited"
                        ):
                            sample_cpu(child.pid, 0.5)
                    else:
                        usage = sample_cpu(os.getpid(), 0.5)
                        self.assertNotIn("sleep", usage)
                        self.assertIn(process_tree(os.getpid())[os.getpid()], usage)
                finally:
                    reaper.join()

    def test_cpu_sample_excludes_a_web_process_outside_the_browser_tree(self):
        worker = (
            "import time; from pathlib import Path; "
            "Path('/proc/self/comm').write_bytes(b'WPEWebProcess'); "
            "print('ready', flush=True); time.sleep(10)"
        )
        with (
            subprocess.Popen(
                [sys.executable, "-c", worker], stdout=subprocess.PIPE
            ) as outside,
            subprocess.Popen(["sleep", "10"]) as root,
        ):
            try:
                self.assertEqual(outside.stdout.readline(), b"ready\n")
                self.assertEqual(set(sample_cpu(root.pid, 0.05)), {"sleep"})
                self.assertEqual(set(sample_cpu(outside.pid, 0.05)), {"WPEWebProcess"})
            finally:
                outside.terminate()
                root.terminate()

    def test_delayed_sample_uses_actual_elapsed_time(self):
        def delayed_wakeup(_):
            end = time.process_time() + 0.15
            while time.process_time() < end:
                pass

        name = process_tree(os.getpid())[os.getpid()]
        with patch("perf.time.sleep", delayed_wakeup):
            usage = sample_cpu(os.getpid(), 0.03)
        self.assertGreater(usage[name], 0)
        # Allow one counter tick of rounding for this single-thread workload.
        self.assertLessEqual(usage[name], 110)

    def test_unreaped_browser_is_not_reported_as_idle(self):
        with subprocess.Popen([sys.executable, "-c", "raise SystemExit(17)"]) as child:
            # Wait for exit but keep the /proc entry until the context manager reaps it.
            status = os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOWAIT)
            self.assertEqual(status.si_status, 17)
            with self.assertRaisesRegex(RuntimeError, f"process {child.pid} exited"):
                sample_cpu(child.pid, 0.05)

    @unittest.skipUnless(
        (SCRIPT.parents[1] / "target/release/browser").is_file(),
        "requires the release browser",
    )
    def test_report_requires_animation_in_the_real_browser(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "sample"
            alias = Path(tmp) / "perf-browser-control"
            alias.symlink_to((SCRIPT.parents[1] / "target/release/browser").resolve())
            # Mark screenshot time in the real app log, after the CPU sample ends.
            grim = shutil.which("grim")
            self.assertIsNotNone(grim)
            capture = Path(tmp) / "grim"
            capture.write_text(
                f"#!{sys.executable}\nimport os, sys\nfrom pathlib import Path\n"
                "with (Path(sys.argv[-1]).parent / 'app.log').open('a') as log:\n"
                "    log.write('browser::stats screenshot sentinel\\n')\n"
                f"os.execv({grim!r}, [{grim!r}, *sys.argv[1:]])\n"
            )
            capture.chmod(0o700)
            for name, focus in [("loaded", "600,20"), ("missed", "1100,600")]:
                with self.subTest(name=name):
                    result = subprocess.run(
                        [
                            sys.executable,
                            SCRIPT,
                            out,
                            "--binary",
                            alias.name,
                            "--seconds=.2",
                            f"--focus={focus}",
                        ],
                        env={
                            **os.environ,
                            "HOME": tmp,
                            "PATH": tmp + os.pathsep + os.environ["PATH"],
                        },
                        capture_output=True,
                        text=True,
                        timeout=45,
                    )
                    report = out / "perf.json"
                    screenshot = out / "animated.png"
                    if name == "missed":
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn("animation did not start", result.stderr)
                        self.assertFalse(report.exists())
                        self.assertFalse(screenshot.exists())
                    else:
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertTrue(screenshot.is_file())
                        sample = json.loads(report.read_bytes())
                        self.assertIn("browser", sample["cpu_percent_of_one_core"])
                        marker = "browser::stats screenshot sentinel"
                        self.assertIn(
                            marker, (out / "app.log").read_text(errors="replace")
                        )
                        self.assertNotIn(marker, sample["stage_logs"])

    def test_invalid_focus_fails_before_creating_seat(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "sample"
            for point in ("12", "12,34,56", "12,x", ",34"):
                with self.subTest(point=point):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, f"--focus={point}"],
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(
                        "--focus: expected two integer coordinates: X,Y", result.stderr
                    )
                    self.assertFalse(out.exists())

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
