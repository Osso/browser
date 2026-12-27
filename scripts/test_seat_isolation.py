from contextlib import chdir
import json
import os
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from seat import Seat


class CompositorIsolationTest(unittest.TestCase):
    def setUp(self):
        self.out = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(
            patch.dict(os.environ, {"NIRI_SOCKET": str(self.out / "parent.sock")})
        )

    def test_setting_text_scale_keeps_the_profile_color_scheme(self):
        keyfile = self.out / "config/glib-2.0/settings/keyfile"
        keyfile.parent.mkdir(parents=True)
        keyfile.write_text(
            "[org/gnome/desktop/interface]\ncolor-scheme='prefer-light'\ntext-scaling-factor=1.0\n"
        )
        with (
            patch("seat.TEXT_SCALE", 1.5),
            Seat(["sleep", "30"], self.out, renderer="pixman") as seat,
        ):
            get = ("gsettings", "get", "org.gnome.desktop.interface")
            self.assertEqual(seat.run(*get, "color-scheme").strip(), "'prefer-light'")
            self.assertEqual(float(seat.run(*get, "text-scaling-factor")), 1.5)

    def test_a_profile_without_a_color_scheme_is_dark(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
            scheme = seat.run("gsettings", "get", "org.gnome.desktop.interface", "color-scheme")
            self.assertEqual(scheme.strip(), "'prefer-dark'")

    def test_text_scale_reaches_the_overridden_profile(self):
        run_dir = self.out / "run"
        config = self.out / "shared-profile/config"
        with (
            patch("seat.TEXT_SCALE", 1.5),
            Seat(
                ["sleep", "30"],
                run_dir,
                renderer="pixman",
                env={"XDG_CONFIG_HOME": str(config)},
            ) as seat,
        ):
            observed = seat.run(
                "gsettings", "get", "org.gnome.desktop.interface", "text-scaling-factor"
            )
            self.assertEqual(float(observed), 1.5)
            self.assertFalse((run_dir / "config/glib-2.0/settings/keyfile").exists())

    def test_missing_launcher_cleans_runtime_and_keeps_diagnostic_log(self):
        scratch = self.out / "scratch"
        scratch.mkdir()
        artifacts = self.out / "artifacts"
        with patch.object(tempfile, "tempdir", str(scratch)):
            with self.assertRaises(FileNotFoundError) as caught:
                Seat(["sleep", "30"], artifacts, env={"PATH": str(scratch)})
        self.assertEqual(caught.exception.filename, "dbus-run-session")
        self.assertEqual(list(scratch.iterdir()), [])
        self.assertTrue((artifacts / "app.log").is_file())

    def test_regular_files_cannot_signal_compositor_readiness(self):
        for launcher, endpoint, scale in (
            ("cage", "wayland-7", None),
            ("niri", "niri.wayland-7.123.sock", 1),
        ):
            with self.subTest(launcher=launcher):
                directory = self.out / launcher
                directory.mkdir()
                stub = directory / launcher
                stub.write_text(
                    f"#!{sys.executable}\nimport os, time\nfrom pathlib import Path\n"
                    f"(Path(os.environ['XDG_RUNTIME_DIR']) / {endpoint!r}).touch()\n"
                    "print('not a socket', flush=True)\ntime.sleep(0.5)\nraise SystemExit(19)\n"
                )
                stub.chmod(0o700)
                env = {"PATH": str(directory) + os.pathsep + os.environ["PATH"]}
                with self.assertRaisesRegex(RuntimeError, "cage exited"):
                    with Seat(
                        ["true"], directory, renderer="pixman", env=env, scale=scale
                    ):
                        self.fail("regular file accepted as a compositor socket")
                self.assertIn("not a socket", (directory / "app.log").read_text())

    def test_nested_ipc_without_a_display_is_not_ready(self):
        niri = self.out / "niri"
        niri.write_text(
            f"#!{sys.executable}\nimport os, socket, time\nfrom pathlib import Path\n"
            "ipc = socket.socket(socket.AF_UNIX)\n"
            "ipc.bind(str(Path(os.environ['XDG_RUNTIME_DIR']) / 'niri.wayland-77.123.sock'))\n"
            "ipc.listen(); print('IPC listening', flush=True); time.sleep(0.6)\n"
        )
        niri.chmod(0o700)
        env = {"PATH": str(self.out) + os.pathsep + os.environ["PATH"]}
        with self.assertRaisesRegex(RuntimeError, "before nested niri was ready"):
            with Seat(["true"], self.out, renderer="pixman", scale=1, env=env):
                self.fail("IPC socket alone was accepted as a ready display")
        self.assertIn("IPC listening", (self.out / "app.log").read_text())

    def test_nested_startup_reports_early_compositor_exit(self):
        niri = self.out / "niri"
        niri.write_text(
            f"#!{sys.executable}\nimport sys, time\ntime.sleep(0.6)\n"
            "sys.exit('nested startup failed')\n"
        )
        niri.chmod(0o700)
        env = {"PATH": os.pathsep.join([str(self.out), os.environ["PATH"]])}
        start = time.monotonic()
        with self.assertRaisesRegex(
            RuntimeError, "before nested niri was ready"
        ) as caught:
            with Seat(["true"], self.out, renderer="pixman", scale=1, env=env):
                self.fail("seat reported ready after compositor failure")
        self.assertLess(time.monotonic() - start, 10)
        log = self.out / "app.log"
        self.assertIn(str(log), str(caught.exception))
        self.assertIn("nested startup failed", log.read_text())

    def test_cleanup_stops_a_detached_child_that_ignores_termination(self):
        code = (
            "import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); "
            "print('ready', flush=True); time.sleep(30)"
        )
        with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
            child = subprocess.Popen(
                [sys.executable, "-c", code],
                env=seat.env,
                start_new_session=True,
                stdout=subprocess.PIPE,
                text=True,
            )
            self.addCleanup(child.wait)
            self.addCleanup(child.kill)
            with child.stdout:
                self.assertEqual(child.stdout.readline().strip(), "ready")
        self.assertEqual(child.wait(timeout=2), -signal.SIGKILL)

    def test_partial_pointer_reply_cannot_block_input_or_teardown(self):
        pointer = self.out / "partial-pointer"
        pointer.write_text(
            f"#!{sys.executable}\nimport sys, time\n"
            "sys.stdin.readline(); print('o', end='', flush=True); time.sleep(15)\n"
        )
        pointer.chmod(0o700)
        with patch("seat.VPOINTER", pointer), patch("seat.POINTER_REPLY_TIMEOUT", 1):
            with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
                start = time.monotonic()
                with self.assertRaisesRegex(
                    RuntimeError, "move 12 34.*no complete reply"
                ):
                    seat.move(12, 34)
                self.assertLess(time.monotonic() - start, 5)
                self.assertIsNotNone(seat.vpointer.poll())
        self.assertFalse(seat.runtime.exists())

    def test_stuck_pointer_cannot_skip_display_cleanup(self):
        pointer = self.out / "pointer"
        pointer.write_text(
            f"#!{sys.executable}\nimport sys, time\n"
            "for command in sys.stdin: print('ok', flush=True)\n"
            "time.sleep(30)\n"
        )
        pointer.chmod(0o700)
        with (
            patch("seat.VPOINTER", pointer),
            self.assertRaises(subprocess.TimeoutExpired),
        ):
            with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
                seat.move(1, 1)
        self.assertIsNotNone(seat.vpointer.poll())
        self.assertFalse(seat.alive())
        self.assertFalse(seat.runtime.exists())

    def test_capture_uses_private_display_with_stale_parent_socket_fd(self):
        with (
            patch.dict(os.environ, {"WAYLAND_SOCKET": "98765"}),
            Seat(["sleep", "30"], self.out, renderer="pixman") as seat,
        ):
            image = seat.screenshot("private-display")
            self.assertEqual(image.read_bytes()[:8], b"\x89PNG\r\n\x1a\n")

    def test_cage_only_has_no_niri_endpoint(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
            inherited = seat.run(
                sys.executable,
                "-c",
                "import os; print(os.getenv('NIRI_SOCKET', 'unset'))",
            )
            self.assertEqual(inherited.strip(), "unset")
            with self.assertRaisesRegex(RuntimeError, "requires nested niri"):
                seat.wait_for_window("browser")

    def test_child_reaches_enpass_fixture_under_overridden_state_home(self):
        child_cwd = self.out / "elsewhere"
        child_cwd.mkdir()
        with (
            chdir(self.out),
            Seat(
                ["sleep", "30"],
                self.out / "run",
                renderer="pixman",
                env={"XDG_STATE_HOME": "profile/state"},
            ) as seat,
        ):
            seat.enpass_socket.parent.mkdir(parents=True)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(seat.enpass_socket))
                server.listen()
                server.settimeout(2)
                seat.run(
                    sys.executable,
                    "-c",
                    "import os, socket, sys; from pathlib import Path; os.chdir(sys.argv[1]); "
                    "s = socket.socket(socket.AF_UNIX); "
                    "s.connect(str(Path(os.environ['XDG_STATE_HOME']) / 'enpass-gui/socket')); "
                    "s.sendall(b'fixture'); s.close()",
                    str(child_cwd),
                )
                connection, _ = server.accept()
                with connection, connection.makefile("rb") as stream:
                    self.assertEqual(stream.read(), b"fixture")

    def test_empty_profile_override_does_not_start_the_seat(self):
        with self.assertRaisesRegex(ValueError, "nonempty XDG_CONFIG_HOME"):
            Seat(["sleep", "30"], self.out, env={"XDG_CONFIG_HOME": ""})

    def test_relative_output_keeps_profile_paths_after_child_changes_directory(self):
        out = self.out / "seat"
        child_cwd = self.out / "elsewhere"
        child_cwd.mkdir()
        with Seat(
            ["sleep", "30"], Path(os.path.relpath(out)), renderer="pixman"
        ) as seat:
            observed = seat.run(
                sys.executable,
                "-c",
                "import os, sys; from pathlib import Path; os.chdir(sys.argv[1]); "
                "print(*(Path(os.environ[key]).resolve() for key in sys.argv[2:]), sep='\\n')",
                str(child_cwd),
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_CACHE_HOME",
                "XDG_STATE_HOME",
            )
            self.assertEqual(
                observed.splitlines(),
                [str(out / name) for name in ("config", "data", "cache", "state")],
            )

    def test_nested_app_logs_to_literal_output_directory(self):
        out = self.out / "run $1"
        app = [
            sys.executable,
            "-c",
            "import sys; print('app exit status 0'); sys.stdout.write(sys.argv[1]); sys.exit(17)",
            "argument with spaces",
        ]
        with Seat(app, out, renderer="pixman", scale=1) as seat:
            with self.assertRaisesRegex(AssertionError, "app exited with status 17"):
                seat.wait_for_app_exit(timeout=5)
            lines = (out / "app.log").read_text(errors="replace").splitlines()
            self.assertIn("argument with spaces", lines)
            self.assertIn("app exit status 17", lines)

    def test_window_wait_reports_early_app_exit_while_compositor_is_alive(self):
        for status in (0, 17):
            with (
                self.subTest(status=status),
                Seat(
                    [sys.executable, "-c", f"raise SystemExit({status})"],
                    self.out,
                    renderer="pixman",
                    scale=1,
                ) as seat,
            ):
                start = time.monotonic()
                with self.assertRaisesRegex(
                    RuntimeError, f"status {status} before browser was focused"
                ) as caught:
                    seat.wait_for_window("browser", timeout=10)
                self.assertLess(time.monotonic() - start, 5)
                self.assertIn(str(self.out / "app.log"), str(caught.exception))
                self.assertTrue(seat.alive())

    def test_window_wait_deadline_includes_compositor_query(self):
        with (
            Seat(["sleep", "30"], self.out, renderer="pixman") as seat,
            socket.socket(socket.AF_UNIX) as listener,
        ):
            endpoint = seat.runtime / "silent.sock"
            listener.bind(str(endpoint))
            listener.listen()
            listener.settimeout(2)
            seat.env["NIRI_SOCKET"] = str(endpoint)
            start = time.monotonic()
            with self.assertRaisesRegex(
                RuntimeError, "no focused browser window"
            ) as caught:
                seat.wait_for_window("browser", timeout=0.5)
            self.assertLess(time.monotonic() - start, 2)
            self.assertIn(str(self.out / "app.log"), str(caught.exception))
            connection, _ = listener.accept()
            with connection, connection.makefile("rb") as request:
                connection.settimeout(2)
                self.assertEqual(json.loads(request.read()), "FocusedWindow")

    def test_running_app_has_no_exit_status(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman", scale=1) as seat:
            with self.assertRaisesRegex(AssertionError, "no app exit status recorded"):
                seat.wait_for_app_exit(timeout=0)

    def test_nested_seat_uses_its_private_niri(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman", scale=1) as seat:
            endpoint = Path(seat.run("printenv", "NIRI_SOCKET").strip())
            self.assertEqual(endpoint.parent, seat.runtime)
            self.assertTrue(endpoint.is_socket())
            self.assertTrue(json.loads(seat.run("niri", "msg", "--json", "outputs")))
