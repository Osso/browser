"""Check the installed CLI and Browser on an isolated Enpass test-rp seat.

Start the private seat, pinned Browser and unlocked disposable test-rp vault.
The localhost form reports Waiting, Exact synthetic fill, or Unexpected submit
in #status, and exposes #clear. Run before and after a native password pick
in the same Browser process. Never use a normal desktop profile.
"""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import uuid
from pathlib import Path


def check(seat_file, port, wrong_port, approved):
    seat = json.loads(seat_file.read_text())
    runtime = Path(seat["XDG_RUNTIME_DIR"]).resolve(strict=True)
    original = Path(os.environ["XDG_RUNTIME_DIR"]).resolve()
    if runtime == original or not runtime.is_relative_to(seat_file.resolve().parent):
        raise ValueError("expected a private runtime inside the test seat")
    env = dict(
        os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_STATE_HOME=seat["XDG_STATE_HOME"]
    )
    env.pop("BROWSER_CLI_TAB", None)
    env.pop("BROWSER_CLI_SESSION", None)
    # Pi and Browser both resolve sockets under XDG_RUNTIME_DIR. Only the
    # real signer needs the original runtime until Pi has a socket option.
    signer = shutil.which("pi")
    if not signer:
        raise RuntimeError("Pi signer not installed")
    with tempfile.TemporaryDirectory(dir=runtime) as directory:
        launcher = Path(directory) / "pi"
        launcher.write_text(
            "#!/usr/bin/python3 -I\nimport os, sys\n"
            f"os.environ['XDG_RUNTIME_DIR'] = {str(original)!r}\n"
            f"os.execv({signer!r}, ['pi', *sys.argv[1:]])\n"
        )
        launcher.chmod(0o700)
        env["PATH"] = directory + os.pathsep + env["PATH"]
        check_fill(env, port, wrong_port, approved)


def check_fill(env, port, wrong_port, approved):
    cli = Path.home() / ".cargo/bin/browser-cli"
    session = f"synthetic-fill-{uuid.uuid4().hex}"
    origin = f"http://localhost:{port}"
    other = f"http://localhost:{wrong_port}"
    if port == wrong_port:
        raise ValueError("use distinct fixture ports")

    def call(*args, refusal=None):
        result = subprocess.run(
            [cli, "--browser", "browser", "--session", session, *args],
            env=env,
            check=False,
            capture_output=True,
            text=True,
            timeout=75,
        )
        if refusal:
            if not result.returncode or refusal not in result.stderr.lower():
                raise AssertionError(f"expected {refusal} from {args[0]}")
        elif result.returncode:
            raise AssertionError(f"{args[0]} failed: exit {result.returncode}")
        return result.stdout.strip()

    def status(expected):
        if call("get", "text", "#status") != expected:
            raise AssertionError(f"expected fixture status {expected}")

    def fill(site, account, refusal=None):
        status("Waiting")
        response = call(
            "enpass-fill", "--origin", site, "--username", account, refusal=refusal
        )
        if not refusal and response != "✓ Enpass fill completed":
            raise AssertionError("unexpected fill response")
        status("Waiting" if refusal else "Exact synthetic fill")

    call("open", origin + "/index.html")
    try:
        call("wait", "#status", "--ready")
        call("click", "#clear")
        if not approved:
            fill(origin, "agent-test-user", "denied")
            print("PASS no native grant: denied")
            return
        fill(other, "agent-test-user", "unavailable")
        fill(origin, "other-site-user", "denied")
        fill(origin, "test-rp-user", "denied")
        fill(origin, "agent-test-user")
        print(
            "PASS caller mismatch, wrong site, wrong port, exact synthetic fill without submission"
        )
    finally:
        call("close")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("seat", type=Path)
    parser.add_argument("port", type=int)
    parser.add_argument("wrong_port", type=int)
    parser.add_argument("--approved", action="store_true")
    args = parser.parse_args()
    check(args.seat, args.port, args.wrong_port, args.approved)
