"""Run one ignored WPE test with a private runtime directory and session bus.

Run: python3 -B scripts/wpe_test.py engine::shared_view::fixture::shared_document_fixture

With the user's own runtime directory, the test bus starts a second document
portal over the live one and breaks it. This bus has no services to start.
"""

import argparse
import os
import signal
import subprocess
import tempfile
from pathlib import Path

from seat import BUS_CONFIG, ROOT

DESKTOP = {"DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("test", help="full name of the test")
    parser.add_argument("cargo_args", nargs="*", help="cargo options, after --")
    args = parser.parse_args()
    build = ["cargo", "test", "--bin", "browser", *args.cargo_args]
    subprocess.run([*build, "--no-run"], cwd=ROOT, check=True)
    # mkdtemp creates the directory with mode 0700.
    with tempfile.TemporaryDirectory(prefix="browser-wpe-") as directory:
        bus = Path(directory) / "bus.conf"
        bus.write_text(BUS_CONFIG)
        env = {key: value for key, value in os.environ.items() if key not in DESKTOP}
        env["XDG_RUNTIME_DIR"] = directory
        test = ["--", "--ignored", "--exact", args.test]
        command = ["dbus-run-session", f"--config-file={bus}", "--", *build, *test]
        process = subprocess.Popen(command, cwd=ROOT, env=env, start_new_session=True)
        try:
            return process.wait(timeout=300)
        finally:
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass


if __name__ == "__main__":
    raise SystemExit(main())
