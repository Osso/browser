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

from presenter_lifetime_check import measure_buffers, navigate
from seat import Seat, serve_fixtures

FATAL_DIAGNOSTIC = re.compile(
    r"^browser: shared Wayland display failed: .*; errno=Some\((\d+)\) "
    r"sampled_client_id_high_water=(\d+) open_fds=Some\((\d+)\) "
    r"vm_rss_kib=Some\((\d+)\) uptime_ms=Some\((\d+)\)$",
    re.MULTILINE,
)


def wait_for_page(log: Path, child: subprocess.Popen):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and child.poll() is None:
        _, frames, _, _ = measure_buffers(log.read_text(errors="replace"))
        if frames:
            return
        time.sleep(0.1)
    raise RuntimeError(f"browser did not present a page; see {log}")


def disconnect(out: Path, binary: Path, url: str) -> tuple[int, str]:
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
                    navigate(seat, url)
                    wait_for_page(log, child)
                    display.shutdown(socket.SHUT_RDWR)
                    try:
                        status = child.wait(timeout=10)
                    except subprocess.TimeoutExpired as error:
                        raise RuntimeError(f"browser stayed alive after disconnect; see {log}") from error
                    # The compositor must still respond: only this browser lost its socket.
                    seat.run("niri", "msg", "--json", "windows")
                finally:
                    if child.poll() is None:
                        child.kill()
        return status, log.read_text(errors="replace")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    server = serve_fixtures()
    url = f"http://127.0.0.1:{server.server_address[1]}/input.html?animate"
    try:
        status, log = disconnect(args.out.resolve(), args.binary.resolve(), url)
    finally:
        server.shutdown()
        server.server_close()
    diagnostics = FATAL_DIAGNOSTIC.findall(log)
    print(f"Browser exit status: {status}")
    for line in FATAL_DIAGNOSTIC.finditer(log):
        print(line[0])
    passed = (status == 1 and len(diagnostics) == 1 and int(diagnostics[0][0]) == errno.EPIPE
              and all(int(value) > 0 for value in diagnostics[0][1:]))
    print(f"{'PASS' if passed else 'FAIL'} dead display exits nonzero with one resource diagnostic")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
