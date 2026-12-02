"""Owner-assisted acceptance: normal browser, fresh profile, existing Enpass GUI.

Run from the desktop: python scripts/google_passkey_check.py
Use the in-field key to choose the saved Google account. Choose Enpass for the
passkey, approve in Enpass, and complete any Google-owned prompts yourself.
No synthetic input, screenshots, credential inspection, or saved cookies.
"""

import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from urllib.parse import urlencode, urlsplit

ROOT = Path(__file__).resolve().parents[1]
DEST = "https://myaccount.google.com/signinoptions/passkeys"
START = "https://accounts.google.com/ServiceLogin?" + urlencode(
    {"continue": DEST, "hl": "en"}
)
RECEIPT = "Enpass assertion for https://accounts.google.com"


def prepare_profile(root, socket):
    env = dict(os.environ)
    for name in ("CONFIG", "DATA", "STATE", "CACHE"):
        directory = root / name.lower()
        directory.mkdir(mode=0o700)
        env[f"XDG_{name}_HOME"] = str(directory)
    env.pop("WEBKIT_INSPECTOR_SERVER", None)
    env.pop("WEBKIT_INSPECTOR_HTTP_SERVER", None)
    env["RUST_LOG"] = "off,browser::passkey_receipt=debug"
    bridge = root / "state/enpass-gui"
    bridge.mkdir()
    (bridge / "socket").symlink_to(socket)
    session = root / "data/browser/session.json"
    session.parent.mkdir()
    session.write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_panel": "tabs",
                        "active_tab": 1,
                        "panels": [{"id": "tabs", "active_tab": 1}],
                        "tabs": [
                            {
                                "id": 1,
                                "panel": "tabs",
                                "url": START,
                                "title": "Google sign-in",
                                "container": None,
                            }
                        ],
                    }
                ]
            }
        )
    )
    return env, session


def reached_settings(session):
    windows = json.loads(session.read_text())["windows"]
    for window in windows:
        for tab in window["tabs"]:
            location = urlsplit(tab["url"])
            if (
                location.scheme == "https"
                and location.netloc == "myaccount.google.com"
                and re.fullmatch(r"(?:/u/\d+)?/signinoptions/passkeys/?", location.path)
                and "passkey" in tab["title"].lower()
            ):
                return True
    return False


def observe(process, log, session, timeout=300):
    deadline = time.monotonic() + timeout
    while process.poll() is None and time.monotonic() < deadline:
        log.seek(0)
        if any(line.rstrip().endswith(RECEIPT) for line in log) and reached_settings(
            session
        ):
            return True
        time.sleep(0.5)
    return False


def main():
    state = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
    socket = state / "enpass-gui/socket"
    if not socket.is_socket():
        raise SystemExit("Enpass is not running. Open Enpass and start the test again.")
    with tempfile.TemporaryDirectory(prefix="google-passkey-") as directory:
        env, session = prepare_profile(Path(directory), socket.absolute())
        # Independent file offsets: reading a partial last line cannot overwrite it.
        trace = Path(directory) / "trace"
        with trace.open("a") as output, trace.open(errors="replace") as log:
            child = subprocess.Popen(
                [ROOT / "target/release/browser"],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=output,
            )
            print(
                "Use Enpass in the new Google sign-in window. Do not use another sign-in method.",
                flush=True,
            )
            try:
                passed = observe(child, log, session)
            except KeyboardInterrupt:
                passed = False
            finally:
                if child.poll() is None:
                    child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
    if not passed:
        raise SystemExit(
            "NOT VERIFIED: no Enpass assertion followed by the protected Google passkey settings page."
        )
    print(
        "PASS: Enpass supplied the Google assertion and the fresh browser reached Google passkey settings."
    )


if __name__ == "__main__":
    main()
