"""Check that a browser-cli tab runs as a visible page while another tab is shown,
and that an ordinary tab the user moves into the Agent panel answers page operations.

Build the desktop browser, then run:
    python scripts/background_tab_check.py OUT [--binary PATH]
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import base64
import hashlib
import json
import os
import socket
import subprocess
import time
from pathlib import Path

from seat import TARGET, Seat, serve_fixtures

# browser-cli eval runs in an isolated script world, so the page reports
# through DOM attributes, which both worlds share.
PROBE = """<!doctype html><title>Probe</title>
<button id=opener aria-expanded=false style="height:40px">Open</button>
<div id=box style="width:50px;height:50px;background:teal"></div>
<script>
const state = document.body.dataset;
const opener = document.getElementById("opener");
state.frames = 0; state.seen = false; state.resized = 0;
new IntersectionObserver(e => { state.seen = e.some(x => x.isIntersecting); })
  .observe(document.getElementById("box"));
new ResizeObserver(() => { state.resized++; }).observe(document.getElementById("box"));
(function tick() { state.frames++; requestAnimationFrame(tick); })();
opener.onclick = () => requestAnimationFrame(() => requestAnimationFrame(() =>
  opener.setAttribute("aria-expanded", "true")));
</script>"""

STATE = (
    "JSON.stringify({visibility: document.visibilityState,"
    " frames: +document.body.dataset.frames,"
    " seen: document.body.dataset.seen === 'true',"
    " resized: +document.body.dataset.resized,"
    " expanded: document.getElementById('opener').getAttribute('aria-expanded')})"
)


def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


class Signer:
    """Signs pcap1 capabilities with a throwaway key pinned in the seat profile."""

    def __init__(self, directory: Path, config_home: Path):
        self.key = directory / "dummy-ed25519.pem"
        subprocess.run(
            ["openssl", "genpkey", "-algorithm", "ed25519", "-out", self.key],
            check=True,
        )
        der = subprocess.run(
            ["openssl", "pkey", "-in", self.key, "-pubout", "-outform", "DER"],
            check=True,
            capture_output=True,
        ).stdout
        raw = der[-32:]
        digest = base64.b64encode(hashlib.sha256(raw).digest()).rstrip(b"=").decode()
        self.fingerprint = f"SHA256:{digest}"
        pin = config_home / "browser/signed-picker-pin.txt"
        pin.parent.mkdir(parents=True, exist_ok=True)
        pin.write_text(
            f"{self.fingerprint}\ned25519 {base64.b64encode(raw).decode()} seat\n"
        )
        pin.chmod(0o600)
        self.message = directory / "capability.msg"

    def token(self, request: dict, session: str = "seat") -> str:
        argument = request.get("argument", "")
        text = lambda name: (
            "none"
            if name not in request
            else request[name]
            if isinstance(request[name], str)
            else json.dumps(request[name])
        )
        now = int(time.time() * 1000)
        payload = json.dumps(
            {
                "v": 1,
                "host": "seat",
                "fingerprint": self.fingerprint,
                "verifier": "browser",
                "capability": "browser",
                "sessionId": session,
                "sessionName": "seat",
                "rootRef": "seat",
                "op": {
                    "command": text("command"),
                    "tab": text("tab"),
                    "instance": text("instance"),
                    "argument": hashlib.sha256(argument.encode()).hexdigest(),
                },
                "nonce": b64(os.urandom(16)),
                "issuedAtMs": now,
                "expiresAtMs": now + 30_000,
            }
        ).encode()
        self.message.write_bytes(b"pi-capability-v1\n" + payload)
        signature = subprocess.run(
            [
                "openssl",
                "pkeyutl",
                "-sign",
                "-inkey",
                self.key,
                "-rawin",
                "-in",
                self.message,
            ],
            check=True,
            capture_output=True,
        ).stdout
        return f"pcap1.{b64(payload)}.{b64(signature)}"


def call(seat: Seat, signer: Signer, request: dict):
    request = dict(request, capability=signer.token(request))
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(10)
        client.connect(str(seat.runtime / "browser/shared-tab.sock"))
        client.sendall(json.dumps(request).encode() + b"\n")
        reply = client.makefile().readline()
    reply = json.loads(reply)
    if not reply["ok"]:
        raise AssertionError(f"{request['command']}: {reply['error']}")
    return reply["result"]


def wait_for(probe, condition, detail, timeout=10.0):
    deadline = time.monotonic() + timeout
    while True:
        value = probe()
        if condition(value):
            return value
        if time.monotonic() > deadline:
            raise AssertionError(f"{detail}: {value}")
        time.sleep(0.2)


# Agent is panel 4 of the default layout.
PREFS = '"shortcuts.move_tabs_to_panel_4" = "alt-shift-m"\n'


def check_moved_tab(seat: Seat, signer: Signer):
    """The shown tab keeps its own container when it moves into the Agent panel."""
    seat.key("m", ("alt", "shift"))
    rows = wait_for(
        lambda: json.loads(call(seat, signer, {"tab": 0, "command": "list"})),
        lambda rows: any(row["url"].endswith("/shown.html") for row in rows),
        "the moved tab was not listed",
    )
    tab = next(row["id"] for row in rows if row["url"].endswith("/shown.html"))
    title = call(seat, signer, {"tab": tab, "command": "title"})
    if title != "Shown":
        raise AssertionError(f"moved tab title: {title!r}")
    snapshot = call(seat, signer, {"tab": tab, "command": "snapshot", "argument": ""})
    if "Moved" not in snapshot:
        raise AssertionError(f"moved tab snapshot lacks its button: {snapshot}")
    print("PASS moved ordinary tab: title and snapshot answer in the Agent panel")


def check(out: Path, binary: Path, renderer: str):
    web = out / "web"
    web.mkdir(parents=True, exist_ok=True)
    (web / "probe.html").write_text(PROBE)
    (web / "shown.html").write_text(
        "<!doctype html><title>Shown</title><p>Shown tab<button>Moved</button>"
    )
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(PREFS)
    with serve_fixtures(web) as server:
        origin = f"http://localhost:{server.server_port}"
        signer = Signer(out, out / "config")
        with Seat(
            [str(binary), f"{origin}/shown.html"], out, renderer=renderer, scale=1
        ) as seat:
            socket_path = seat.runtime / "browser/shared-tab.sock"
            wait_for(socket_path.exists, bool, "shared-tab socket", timeout=20)
            row = json.loads(
                call(
                    seat,
                    signer,
                    {
                        "tab": 0,
                        "command": "new",
                        "argument": f"{origin}/probe.html",
                    },
                )
            )
            tab = row["id"]
            # eval replies with the JSON encoding of the script's string result.
            state = lambda: json.loads(
                json.loads(
                    call(
                        seat,
                        signer,
                        {
                            "tab": tab,
                            "command": "eval",
                            "argument": STATE,
                        },
                    )
                )
            )
            first = wait_for(
                state, lambda s: s["frames"] > 0, "background tab never ran a frame"
            )
            time.sleep(1)
            second = state()
            if second["visibility"] != "visible":
                raise AssertionError(f"background tab is {second['visibility']}")
            if second["frames"] < first["frames"] + 20:
                raise AssertionError(f"animation frames stalled: {first} then {second}")
            if not second["seen"] or second["resized"] < 1:
                raise AssertionError(f"observers did not run: {second}")
            call(seat, signer, {"tab": tab, "command": "click", "argument": "#opener"})
            wait_for(
                state, lambda s: s["expanded"] == "true", "rAF click handler stalled"
            )
            seat.screenshot("shown-tab")
            title = call(seat, signer, {"tab": tab, "command": "title"})
            print(
                f"PASS background CLI tab ({title}): visibilityState visible, "
                f"{second['frames'] - first['frames']} animation frames in 1 s, "
                "IntersectionObserver and ResizeObserver ran, rAF click handler completed"
            )
            check_moved_tab(seat, signer)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve(), args.renderer)
