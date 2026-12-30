"""Private headless Wayland seat for driving the browser in tests.

Starts `cage` on wlroots' headless backend with its own XDG_RUNTIME_DIR and
D-Bus session, so nothing reaches the user's compositor, input or bus.
Input goes through the virtual pointer/keyboard protocols (wlrctl, wtype);
screenshots through wlr-screencopy (grim).
"""

import argparse
import functools
import http.server
import json
import os
import re
import selectors
import shutil
import signal
import stat
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from layout import ROOT, TEXT_SCALE

BROWSER_CLI = "/usr/local/bin/browser-cli"

# Built by `cargo build --example vpointer`.
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
VPOINTER = TARGET.resolve() / "debug/examples/vpointer"
POINTER_REPLY_TIMEOUT = 20
FIXTURES = Path(__file__).resolve().parent / "fixtures"


def executable_path(value: str) -> Path:
    path = Path(value).resolve()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise argparse.ArgumentTypeError(f"not an executable file: {path}")
    return path


def bounded_byte_offset(digits: str, size: int) -> int:
    significant = digits.lstrip("0") or "0"
    if len(significant) > len(str(size)):
        return size
    return min(int(significant), size)


class RangeHandler(http.server.SimpleHTTPRequestHandler):
    """Static files with single byte-range requests, as media servers have.
    GStreamer's qtdemux needs them to find an MP4's index and position."""

    def do_GET(self):
        match = re.fullmatch(
            r"bytes=([0-9]*)-([0-9]*)", self.headers.get("Range", ""), re.I
        )
        path = Path(self.translate_path(self.path))
        if not match or not path.is_file():
            return super().do_GET()
        size = path.stat().st_size
        first, last = match.groups()
        if size == 0 or not (first or last):
            return super().do_GET()
        if first:
            start = bounded_byte_offset(first, size)
            end = bounded_byte_offset(last, size - 1) if last else size - 1
        else:
            start = size - bounded_byte_offset(last, size)
            end = size - 1
        if start > end:
            self.send_response(416)
            self.send_header("Content-Range", f"bytes */{size}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        with path.open("rb") as file:
            file.seek(start)
            remaining = end - start + 1
            self.send_response(206)
            self.send_header("Content-Type", self.guess_type(str(path)))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
            self.send_header("Content-Length", str(remaining))
            self.end_headers()
            while remaining:
                chunk = file.read(min(remaining, 64 * 1024))
                if not chunk:
                    raise OSError(f"fixture shortened while serving {path}")
                self.wfile.write(chunk)
                remaining -= len(chunk)


class FixtureServer(http.server.ThreadingHTTPServer):
    """One-shot server: shutdown stops the worker and releases the listening port."""

    def shutdown(self):
        super().shutdown()
        self.server_close()

    def __exit__(self, *exc_info):
        self.shutdown()


def serve_fixtures(
    directory: Path = FIXTURES, *, handler=RangeHandler
) -> FixtureServer:
    """Serves `directory` (default scripts/fixtures) on a free localhost port
    until shutdown() or context exit."""
    factory = functools.partial(handler, directory=str(directory))
    server = FixtureServer(("127.0.0.1", 0), factory)
    try:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    except BaseException:
        # shutdown() waits for serve_forever; no worker is running yet.
        server.server_close()
        raise
    return server


BUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


def seat_processes(runtime: Path) -> list[int]:
    """PIDs of our processes started inside the seat's runtime directory."""
    marker = f"XDG_RUNTIME_DIR={runtime}".encode()
    pids = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit() or int(entry.name) == os.getpid():
            continue
        try:
            if marker in (entry / "environ").read_bytes().split(b"\0"):
                pids.append(int(entry.name))
        except OSError:
            continue
    return pids


NIRI_CONFIG = """output "winit" {{
    scale {scale}
}}
hotkey-overlay {{
    skip-at-startup
}}
prefer-no-csd
layout {{
    gaps 0
    default-column-width {{ proportion 1.0; }}
}}
animations {{
    off
}}
"""


def is_unused_tmp_directory(path: Path) -> bool:
    """Accept only a writable new or empty directory strictly below /tmp."""
    path = path.resolve()
    if Path("/tmp") not in path.parents:
        return False
    candidate = path
    while True:
        try:
            if not stat.S_ISDIR(candidate.stat().st_mode):
                return False
            if not os.access(candidate, os.W_OK | os.X_OK, effective_ids=True):
                return False
            return candidate != path or not any(path.iterdir())
        except FileNotFoundError:
            candidate = candidate.parent
        except OSError:
            # An unreadable directory or a symlink loop is not an unused destination.
            return False


OCR_TIMEOUT_SECONDS = 15


def _ocr_command(image: Path, *args: str, data: bytes | None = None) -> bytes:
    try:
        result = subprocess.run(
            args,
            input=data,
            capture_output=True,
            timeout=OCR_TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(
            f"OCR timed out after {OCR_TIMEOUT_SECONDS}s for {image}"
        ) from error
    if result.returncode:
        raise RuntimeError(f"OCR failed for {image}: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout


def read_image_text(image: Path, *options: str, crop: bytes | None = None) -> str:
    gray = ("magick", str(image) if crop is None else "-", "-colorspace", "gray")
    mean = _ocr_command(image, *gray, "-format", "%[fx:mean]", "info:", data=crop)
    # Invert dim text on dark backgrounds without losing color contrast on light pages.
    if float(mean) < 0.5:
        crop = _ocr_command(image, *gray, "-negate", "png:-", data=crop)
    source = str(image) if crop is None else "stdin"
    return _ocr_command(image, "tesseract", source, "-", *options, data=crop).decode()


def write_desktop_settings(config_home: Path):
    """Sets the text scale, and the dark scheme where the profile has no scheme of its own:
    the checks sample dark colors."""

    def gsettings(action: str, *arguments: str) -> str:
        return subprocess.run(
            ["gsettings", action, "org.gnome.desktop.interface", *arguments],
            env={
                **os.environ,
                "XDG_CONFIG_HOME": str(config_home.resolve()),
                "GSETTINGS_BACKEND": "keyfile",
            },
            check=True,
            stdout=subprocess.PIPE,
            text=True,
        ).stdout.strip()

    gsettings("set", "text-scaling-factor", str(TEXT_SCALE))
    if gsettings("get", "color-scheme") == "'default'":
        gsettings("set", "color-scheme", "prefer-dark")


class Seat:
    """`scale` runs the app inside a nested niri with that output scale,
    since cage's headless output is always scale 1."""

    def __init__(self, app: list[str], out: Path, width=1280, height=800, renderer="gles2", env=None, scale=None):
        out = out.resolve()
        self.out = out
        self.out.mkdir(parents=True, exist_ok=True)
        self.runtime = Path(tempfile.mkdtemp(prefix="browser-seat-"))
        self.size = (width, height)
        self.vpointer = None
        try:
            os.chmod(self.runtime, 0o700)
            self._launch(app, renderer, env, scale)
        except BaseException:
            shutil.rmtree(self.runtime)
            raise
        try:
            self.env["WAYLAND_DISPLAY"] = self._wait_socket()
            self._set_mode()
            if scale is not None:
                self._enter_niri()
        except BaseException:
            self.close()
            raise

    def _launch(self, app, renderer, env, scale):
        out = self.out
        desktop_endpoints = {
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "DBUS_SESSION_BUS_ADDRESS",
            "NIRI_SOCKET",
        }
        base = {k: v for k, v in os.environ.items() if k not in desktop_endpoints}
        base.update(
            XDG_RUNTIME_DIR=str(self.runtime),
            WLR_BACKENDS="headless",
            WLR_RENDERER=renderer,
            WLR_LIBINPUT_NO_DEVICES="1",
            WLR_HEADLESS_OUTPUTS="1",
            GSETTINGS_BACKEND="keyfile",
        )
        if renderer == "pixman":
            base["VK_DRIVER_FILES"] = "/usr/share/vulkan/icd.d/lvp_icd.json"
        overrides = env or {}
        base.update(overrides)
        for directory in ("data", "config", "cache", "state"):
            key = f"XDG_{directory.upper()}_HOME"
            path = overrides.get(key, out / directory)
            if not path:
                raise ValueError(f"private seat requires a nonempty {key}")
            base[key] = str(Path(path).absolute())
        write_desktop_settings(Path(base["XDG_CONFIG_HOME"]))
        # Append mode: the nested niri's app wrapper appends to the same file.
        (out / "app.log").write_text("")
        # A bus with no service directories: nothing gets activated on it, so
        # no portal or gvfs daemon outlives the seat.
        bus_config = self.runtime / "bus.conf"
        bus_config.write_text(BUS_CONFIG)
        if scale is not None:
            niri_config = self.runtime / "niri-config.kdl"
            niri_config.write_text(NIRI_CONFIG.format(scale=scale))
            # niri drops its children's output; keep the app's in our log.
            log = out / "app.log"
            logged = [
                "sh", "-c",
                'exec >>"$1" 2>&1 || exit; record=$2; shift 2; "$@"; status=$?; '
                'printf "\\napp exit status %s\\n" "$status"; printf "%s\\n" "$status" > "$record"',
                "sh", str(log), str(self.runtime / "app.status"), *app,
            ]
            app = ["niri", "-c", str(niri_config), "--", *logged]
        cmd = ["dbus-run-session", f"--config-file={bus_config}", "--", "cage", "-d", "--", *app]
        self.env = base
        with (out / "app.log").open("a") as log:
            self.proc = subprocess.Popen(
                cmd, env=base, stdout=log, stderr=subprocess.STDOUT, start_new_session=True
            )

    @property
    def enpass_socket(self) -> Path:
        return Path(self.env["XDG_STATE_HOME"]) / "enpass-gui/socket"

    def _wait_socket(self, timeout=15.0) -> str:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"cage exited {self.proc.returncode}; see {self.out/'app.log'}")
            for p in self.runtime.glob("wayland-*"):
                if p.is_socket():
                    return p.name
            time.sleep(0.1)
        raise RuntimeError("cage socket did not appear")

    def _enter_niri(self, timeout=15.0):
        """Points input and screenshots at the nested niri instead of cage."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(
                    f"cage exited {self.proc.returncode} before nested niri was ready; "
                    f"see {self.out / 'app.log'}"
                )
            for ipc in self.runtime.glob("niri.wayland-*.sock"):
                display = ipc.name.split(".")[1]
                if ipc.is_socket() and (self.runtime / display).is_socket():
                    self.env.update(NIRI_SOCKET=str(ipc), WAYLAND_DISPLAY=display)
                    return
            time.sleep(0.1)
        raise RuntimeError(
            f"nested niri IPC and display sockets did not appear; see {self.out / 'app.log'}"
        )

    def window_ids(self, app_id: str) -> list[int]:
        windows = json.loads(self.run("niri", "msg", "--json", "windows"))
        return [window["id"] for window in windows if window["app_id"] == app_id]

    def wait_for_window(self, app_id: str, timeout=20.0):
        """Wait for the private compositor to focus the app before sending input."""
        if "NIRI_SOCKET" not in self.env:
            raise RuntimeError("window readiness requires nested niri")
        deadline = time.monotonic() + timeout
        while self.alive() and (remaining := deadline - time.monotonic()) > 0:
            try:
                reply = self.run(
                    "niri", "msg", "--json", "focused-window", timeout=remaining
                )
            except subprocess.TimeoutExpired:
                break
            window = json.loads(reply)
            if window is not None and window["app_id"] == app_id:
                return
            if (status := self._app_exit_status()) is not None:
                raise RuntimeError(
                    f"app exited with status {status} before {app_id} was focused; "
                    f"see {self.out / 'app.log'}"
                )
            time.sleep(max(0, min(0.15, deadline - time.monotonic())))
        raise RuntimeError(f"no focused {app_id} window; see {self.out / 'app.log'}")

    def _app_exit_status(self) -> int | None:
        try:
            line = (self.runtime / "app.status").read_text()
        except FileNotFoundError:
            return None
        return int(line) if line.endswith("\n") else None

    def wait_for_app_exit(self, timeout=10.0):
        log = self.out / "app.log"
        deadline = time.monotonic() + timeout
        while True:
            if (status := self._app_exit_status()) is not None:
                if status:
                    raise AssertionError(f"app exited with status {status}; see {log}")
                return
            if time.monotonic() >= deadline:
                # Record what still holds focus so an ignored quit key can be diagnosed.
                image = self.screenshot("exit-timeout")
                focused = self.run("niri", "msg", "--json", "focused-window").strip()
                raise AssertionError(
                    f"no app exit status recorded; focused window {focused}; see {image} and {log}"
                )
            time.sleep(0.15)

    def _set_mode(self):
        # The headless output starts at 1280x720; wlr-randr is not installed,
        # so keep the default when the size matches it.
        self.size = (1280, 720)

    def alive(self) -> bool:
        return self.proc.poll() is None

    def run(self, *cmd: str, timeout: float = 20):
        r = subprocess.run(
            cmd, env=self.env, capture_output=True, text=True, timeout=timeout
        )
        if r.returncode != 0:
            raise RuntimeError(f"{' '.join(cmd)} failed: {r.stderr.strip()}")
        return r.stdout

    def screenshot(self, name: str) -> Path:
        path = self.out / f"{name}.png"
        self.run("grim", str(path))
        return path

    def _pointer(self, command: str):
        """Sends one command to the seat's long-lived virtual pointer."""
        if self.vpointer is None:
            self.vpointer = subprocess.Popen(
                [str(VPOINTER), str(self.size[0]), str(self.size[1])],
                env=self.env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
        self.vpointer.stdin.write(command + "\n")
        self.vpointer.stdin.flush()
        self._wait_pointer_reply(command)

    def _wait_pointer_reply(self, command: str):
        deadline = time.monotonic() + POINTER_REPLY_TIMEOUT
        reply = bytearray()
        with selectors.DefaultSelector() as selector:
            selector.register(self.vpointer.stdout, selectors.EVENT_READ)
            while (remaining := deadline - time.monotonic()) > 0 and selector.select(
                remaining
            ):
                chunk = os.read(self.vpointer.stdout.fileno(), 4096)
                if not chunk:
                    raise RuntimeError(
                        f"vpointer {command!r}: exited before completing its reply"
                    )
                reply.extend(chunk)
                if reply.endswith(b"\n"):
                    if reply == b"ok\n":
                        return
                    raise RuntimeError(
                        f"vpointer {command!r}: {reply.decode(errors='replace').strip()}"
                    )
        self.vpointer.kill()
        self.vpointer.wait()
        raise RuntimeError(
            f"vpointer {command!r}: no complete reply within {POINTER_REPLY_TIMEOUT}s"
        )

    def move(self, x: int, y: int):
        self._pointer(f"move {x} {y}")

    def click(self, x: int, y: int, button="left"):
        self.move(x, y)
        time.sleep(0.1)
        self._pointer(f"click {button}")

    def drag(self, start: tuple[int, int], end: tuple[int, int], steps=10):
        self.move(*start)
        self._pointer("down left")
        for i in range(1, steps + 1):
            x = start[0] + (end[0] - start[0]) * i // steps
            y = start[1] + (end[1] - start[1]) * i // steps
            self.move(x, y)
            time.sleep(0.02)
        self._pointer("up left")

    def scroll(self, steps: int):
        self._pointer(f"scroll {steps}")

    def type(self, text: str):
        # Each wtype run makes a new virtual keyboard; clients that are still
        # loading its keymap drop the first key, so lead with a harmless one.
        self.run("wtype", "-d", "15", "-k", "Shift_L", "--", text)

    def navigate(self, address: str):
        self.key("l", ("ctrl",))
        self.type(address)
        self.key("Return")

    def key(self, key: str, mods: tuple[str, ...] = ()):
        args = ["wtype", "-k", "Shift_L"]
        for m in mods:
            args += ["-M", m]
        args += ["-k", key]
        for m in reversed(mods):
            args += ["-m", m]
        self.run(*args)

    @staticmethod
    def find_text(image: Path, word: str):
        """Centre of the first OCR word equal to `word`, or None."""
        tsv = read_image_text(image, "tsv")
        for line in tsv.splitlines()[1:]:
            cols = line.split("\t")
            if len(cols) == 12 and cols[11].strip() == word:
                left, top, w, h = map(int, cols[6:10])
                return left + w // 2, top + h // 2
        return None

    @staticmethod
    def text(image: Path) -> str:
        return read_image_text(image)

    def close(self):
        try:
            if self.vpointer is not None:
                self._close_pointer()
        finally:
            self._close_display()

    def _close_pointer(self):
        with self.vpointer.stdout:
            self.vpointer.stdin.close()
            try:
                self.vpointer.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.vpointer.kill()
                self.vpointer.wait()
                raise

    def _close_display(self):
        if self.alive():
            os.killpg(self.proc.pid, signal.SIGTERM)
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(self.proc.pid, signal.SIGKILL)
                self.proc.wait()
        left = seat_processes(self.runtime)
        for sig in (signal.SIGTERM, signal.SIGKILL):
            if not left:
                break
            for pid in left:
                try:
                    os.kill(pid, sig)
                except ProcessLookupError:
                    pass
            time.sleep(0.5)
            left = seat_processes(self.runtime)
        shutil.rmtree(self.runtime, ignore_errors=True)
        if left:
            raise RuntimeError(f"seat processes survived cleanup: {left}")

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
