"""Cut the browser's Wayland connection without stopping the private compositor.

Build the browser, then run: python scripts/presenter_failure_check.py OUT BROWSER
"""

import argparse
import errno
import re
import socket
import subprocess
import time
from pathlib import Path

from presenter_lifetime_check import measure_buffers
from seat import Seat, serve_fixtures
from terminate_check import saved_tabs, wait_for_tabs

FAILURE_PREFIX = "browser: shared Wayland display failed:"
FATAL_DIAGNOSTIC = re.compile(
    re.escape(FAILURE_PREFIX) + r" .*; errno=Some\((\d+)\) "
    r"sampled_client_id_high_water=(\d+) open_fds=Some\((\d+)\) "
    r"vm_rss_kib=Some\((\d+)\) uptime_ms=Some\((\d+)\)",
)


def wait_for_page(log: Path, child: subprocess.Popen):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and child.poll() is None:
        _, frames, _ = measure_buffers(log.read_text(errors="replace"))
        if frames:
            return
        time.sleep(0.1)
    raise RuntimeError(f"browser did not present a page; see {log}")


def disconnect(out: Path, binary: Path, url: str, profile: str) -> tuple[int, str, tuple[int, int]]:
    data = out / "data" / profile
    with Seat(["sleep", "infinity"], out, scale=13 / 12) as seat:
        path = seat.runtime / seat.env["WAYLAND_DISPLAY"]
        log = out / "browser.log"
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as display, log.open("w") as stream:
            display.connect(str(path))
            fd = display.fileno()
            env = {**seat.env, "WAYLAND_SOCKET": str(fd), "WAYLAND_DEBUG": "client", "RUST_LOG": "warn"}
            with subprocess.Popen([binary], env=env, pass_fds=(fd,), stdout=stream,
                                  stderr=subprocess.STDOUT) as child:
                try:
                    seat.wait_for_window("browser")
                    seat.navigate(url)
                    wait_for_page(log, child)
                    wait_for_tabs(data, 1)
                    seat.key("t", ("ctrl",))
                    # Cut inside the 250 ms save delay, so only an orderly quit saves this tab.
                    time.sleep(0.1)
                    before = saved_tabs(data)
                    started = time.monotonic()
                    display.shutdown(socket.SHUT_RDWR)
                    try:
                        status = child.wait(timeout=10)
                    except subprocess.TimeoutExpired as error:
                        raise RuntimeError(f"browser stayed alive after disconnect; see {log}") from error
                    print(f"Browser exited after {time.monotonic() - started:.3f}s")
                    # The compositor must still respond: only this browser lost its socket.
                    seat.run("niri", "msg", "--json", "windows")
                finally:
                    if child.poll() is None:
                        child.kill()
        return status, log.read_text(errors="replace"), (before, saved_tabs(data))


def check_disconnect(status: int, log: str) -> bool:
    diagnostics = [line for line in log.splitlines() if line.startswith(FAILURE_PREFIX)]
    print(f"Browser exit status: {status}")
    for line in diagnostics:
        print(line)
    if status != 1 or len(diagnostics) != 1:
        return False
    match = FATAL_DIAGNOSTIC.fullmatch(diagnostics[0])
    return match is not None and int(match[1]) == errno.EPIPE and all(
        int(value) > 0 for value in match.groups()[1:]
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--profile", choices=("browser-agent", "browser"), default="browser")
    args = parser.parse_args()
    server = serve_fixtures()
    url = f"http://127.0.0.1:{server.server_address[1]}/input.html?animate"
    try:
        status, log, tabs = disconnect(
            args.out.resolve(), args.binary.resolve(), url, args.profile
        )
    finally:
        server.shutdown()
        server.server_close()
    passed = check_disconnect(status, log)
    print(f"{'PASS' if passed else 'FAIL'} dead display exits nonzero with one resource diagnostic")
    saved = tabs == (1, 2)
    print(f"{'PASS' if saved else 'FAIL'} the last tab is saved after the display fails: {tabs[0]} -> {tabs[1]}")
    return 0 if passed and saved else 1


if __name__ == "__main__":
    raise SystemExit(main())
