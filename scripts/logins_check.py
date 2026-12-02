"""Enpass password fill in the private Wayland seat.

Build: cargo build --release --bins && cargo build --example vpointer
Run with real Enpass: python scripts/logins_check.py /tmp/logins-proof
Run with a fake socket: python scripts/logins_check.py /tmp/logins-fake-proof --fake
"""

import argparse
import json
import os
import socketserver
import struct
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from queue import Queue

from PIL import Image

from enpass_check import (
    ENPASS,
    TARGET,
    click_prompt_button,
    click_word,
    focus,
    prepare_vault,
    wait_text,
)
from layout import (
    ADDRESS_RIGHT,
    STAR_SIZE,
    STAR_X,
    TOOLBAR_CENTER_Y,
    TOOLBAR_HEIGHT,
    PAGE_MIDDLE,
    ROOT,
)
from links_check import navigate
from seat import Seat, serve_fixtures
from toolbar_check import icon_brightness, ocr

# The key sits just left of the bookmark star; both are one address height - 2 wide.
KEY = (STAR_X - STAR_SIZE, TOOLBAR_CENTER_Y)
POPUP = (ADDRESS_RIGHT - 308, TOOLBAR_HEIGHT, ADDRESS_RIGHT, TOOLBAR_HEIGHT + 133)
POPUP_MESSAGE = (POPUP[0] + 9, POPUP[1] + 8, POPUP[2] - 9, POPUP[1] + 71)
FIRST_ACCOUNT = (POPUP[0] + 95, TOOLBAR_HEIGHT + 48)
FIRST_ACCOUNT_TEXT = (*POPUP_MESSAGE[:3], POPUP[1] + 80)
SECOND_ACCOUNT = (POPUP[0] + 95, TOOLBAR_HEIGHT + 96)
FAKE_PASSWORD = 'fake-rp-secret-"\\-\0🗝'
ACCOUNTS = [
    {"id": "other", "title": "Work account", "username": "work.user"},
    {"id": "rp", "title": "Test RP Login", "username": "test-rp-user"},
]


class EnpassRequest(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(12)
        (size,) = struct.unpack("<I", self.rfile.read(4))
        request = json.loads(self.rfile.read(size))
        self.server.received.put(request)
        reply = self.reply(request)
        if reply is None:
            assert self.rfile.read(1) == b"", "browser did not close the socket"
            self.server.cancelled.put(request)
            return
        data = json.dumps(reply).encode()
        self.wfile.write(struct.pack("<I", len(data)) + data)

    def reply(self, request):
        mode = self.server.mode
        if request["type"] == "logins":
            if mode == "locked":
                return {"type": "locked"}
            return {"type": "logins", "accounts": ACCOUNTS}
        assert request["type"] == "password" and request["id"] == "rp", request
        if mode == "hold":
            return None
        if mode == "approval":
            assert self.server.approved.wait(10), "synthetic approval was not released"
        return {
            "type": "password",
            "username": "test-rp-user",
            "password": FAKE_PASSWORD,
        }


class FakeEnpass(socketserver.ThreadingUnixStreamServer):
    def __init__(self, path):
        self.path = path
        self.mode = "available"
        self.received = Queue()
        self.cancelled = Queue()
        self.approved = threading.Event()
        super().__init__(str(path), EnpassRequest)

    def __enter__(self):
        self.thread = threading.Thread(target=self.serve_forever)
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.shutdown()
        self.thread.join()
        self.server_close()
        self.path.unlink()


def expect_request(fake, origin, kind, **fields):
    expected = {"type": kind, "origin": origin, **fields}
    assert fake.received.get(timeout=10) == expected
    return expected


def popup_text(seat, name, *expected, absent=False, bounds=POPUP_MESSAGE):
    deadline = time.monotonic() + 10
    while True:
        image = seat.screenshot(name)
        seen = ocr(image, bounds)
        matches = [text.lower() in seen for text in expected]
        found = not any(matches) if absent else all(matches)
        if found:
            print(f"PASS {name}: {image}; {seen!r}", flush=True)
            return
        assert time.monotonic() < deadline, f"{image}: {expected!r} vs {seen!r}"
        time.sleep(0.2)


def check_key(seat, origin, fixture):
    navigate(seat, origin.replace("localhost", "127.0.0.1") + fixture)
    absent = wait_text(seat, "key-hidden-on-insecure-origin", "Waiting for credentials")
    navigate(seat, origin + fixture)
    before = icon_brightness(absent, KEY)
    deadline = time.monotonic() + 10
    while True:
        present = seat.screenshot("key-visible-on-localhost")
        after = icon_brightness(present, KEY)
        if after > before + 40:
            wait_text(seat, "login-form-ready", "Waiting for credentials")
            print(
                f"PASS key icon brightness {before} -> {after}: {present}", flush=True
            )
            return
        assert time.monotonic() < deadline, (
            f"expected a visible key at {KEY}; brightness {before} -> {after}"
        )
        time.sleep(0.2)


def inline_key_center(seat, image, label):
    position = seat.find_text(image, label)
    assert position is not None, (
        f"{label} label not found in {image}: {seat.text(image)}"
    )
    with Image.open(image) as screenshot:
        pixels = screenshot.convert("RGB")
        start_x = position[0] + 25
        candidates = []
        for y in range(max(0, position[1] - 24), min(pixels.height, position[1] + 25)):
            run_start = None
            for x in range(start_x, pixels.width):
                red, green, blue = pixels.getpixel((x, y))
                border = (
                    130 <= red <= 240
                    and max(red, green, blue) - min(red, green, blue) <= 8
                )
                if border and run_start is None:
                    run_start = x
                elif not border and run_start is not None:
                    if x - run_start >= 50:
                        candidates.append((x - run_start, run_start, x - 1, y))
                    run_start = None
        assert candidates, f"could not locate the rendered {label} input in {image}"
        _, left, right, _ = max(candidates)
        rows = [
            row
            for length, first, last, row in candidates
            if abs(first - left) <= 3 and abs(last - right) <= 3
        ]
        assert len(rows) >= 2, (
            f"could not locate both borders of the {label} input in {image}"
        )
        return right - 14, (min(rows) + max(rows)) // 2


def check_inline_key(seat, label, screenshot_name, ready_text):
    image = wait_text(seat, f"{screenshot_name}-before-focus", ready_text)
    x, y = inline_key_center(seat, image, label)
    seat.click(x, y)
    deadline = time.monotonic() + 5
    while True:
        focused = seat.screenshot(f"{screenshot_name}-focused-key")
        with Image.open(focused) as screenshot:
            region = screenshot.convert("L").crop((x - 12, y - 12, x + 12, y + 12))
            if sum(region.histogram()[:100]) >= 8:
                break
        assert time.monotonic() < deadline, f"no {label} key at {(x, y)}: {focused}"
        time.sleep(0.1)
    print(f"PASS {screenshot_name}: inline key visible in {focused}", flush=True)
    return x, y


def check_inline(seat, origin, fake):
    navigate(seat, origin + "/logins-username.html")
    key = check_inline_key(seat, "Email", "username-inline", "Username login step")
    seat.click(*key)
    expect_request(fake, origin, "logins")
    popup_text(
        seat, "inline-username-accounts", "Test RP Login", "test-rp-user", bounds=POPUP
    )
    seat.click(*SECOND_ACCOUNT)
    wait_text(seat, "username-only-filled", "Username filled only")
    assert fake.received.empty(), "username-only selection requested a password"

    navigate(seat, origin + "/logins-password.html")
    key = check_inline_key(seat, "Password", "password-inline", "Enter your secret")
    fake.mode = "approval"
    seat.click(*key)
    expect_request(fake, origin, "logins")
    popup_text(
        seat, "inline-password-accounts", "Test RP Login", "test-rp-user", bounds=POPUP
    )
    seat.click(*SECOND_ACCOUNT)
    expect_request(fake, origin, "password", id="rp")
    popup_text(seat, "inline-password-approval", "Approve fill in Enpass")
    fake.approved.set()
    wait_text(seat, "password-only-filled", "Password filled only")


def check_fill(seat, origin, fake):
    navigate(seat, origin + "/logins-form.html?escaped")
    wait_text(seat, "toolbar-form-ready", "Login fixture")
    seat.click(*KEY)
    expect_request(fake, origin, "logins")
    popup_text(
        seat,
        "toolbar-accounts",
        "Work account",
        "work.user",
        "Test RP Login",
        "test-rp-user",
        bounds=POPUP,
    )
    seat.click(*SECOND_ACCOUNT)
    expect_request(fake, origin, "password", id="rp")
    check_filled_page(seat)


def check_filled_page(seat):
    wait_text(
        seat,
        "filled-visible-only",
        "Verified visible fields only and isolated delivery",
    )
    log = (seat.out / "app.log").read_text()
    assert "test-rp-password" not in log and "fake-rp-secret" not in log, (
        "password in log"
    )


def check_cancellation(seat, origin, fake, name, dismiss):
    fake.mode = "hold"
    seat.click(*KEY)
    expect_request(fake, origin, "logins")
    popup_text(seat, f"{name}-accounts", "Test RP Login", bounds=POPUP)
    seat.click(*SECOND_ACCOUNT)
    request = expect_request(fake, origin, "password", id="rp")
    popup_text(seat, f"{name}-approval", "Approve fill in Enpass")
    dismiss()
    assert fake.cancelled.get(timeout=10) == request
    popup_text(seat, f"{name}-closed", "Enpass logins", absent=True)


def check_fake(seat, origin):
    seat.enpass_socket.parent.mkdir(parents=True, exist_ok=True)
    with FakeEnpass(seat.enpass_socket) as fake:
        check_inline(seat, origin, fake)
        check_fill(seat, origin, fake)
        check_cancellation(seat, origin, fake, "escape", lambda: seat.key("Escape"))
        check_cancellation(
            seat, origin, fake, "outside", lambda: seat.click(*PAGE_MIDDLE)
        )
        url = origin + "/logins-form.html?new-document"
        check_cancellation(
            seat, origin, fake, "navigation", lambda: navigate(seat, url)
        )
        wait_text(seat, "new-document-unfilled", "Waiting for credentials")
        fake.mode = "locked"
        seat.click(*KEY)
        expect_request(fake, origin, "logins")
        popup_text(seat, "locked", "Unlock Enpass to see logins")
        seat.key("Escape")
    seat.click(*KEY)
    popup_text(seat, "not-running", "Enpass not running")


def unlock_real_enpass(seat, binary):
    seat.run("niri", "msg", "action", "spawn", "--", str(binary))
    focus(seat, "enpass-gui")
    wait_text(seat, "enpass-login", "Enpass Vault")
    deadline = time.monotonic() + 10
    while not seat.enpass_socket.exists():
        assert time.monotonic() < deadline, "Enpass socket did not appear"
        time.sleep(0.1)
    focus(seat, "browser")
    seat.click(*KEY)
    popup_text(seat, "locked", "Unlock Enpass to see logins")
    seat.key("Escape")
    focus(seat, "enpass-gui")
    login = wait_text(seat, "enpass-unlock", "Enpass Vault")
    click_word(seat, login, "password")
    seat.type("audit-fixture")
    seat.key("Return")
    wait_text(seat, "enpass-unlocked", "Test RP Login")


def check_real(seat, origin, binary):
    seat.click(*KEY)
    popup_text(seat, "not-running", "Enpass not running")
    seat.key("Escape")
    unlock_real_enpass(seat, binary)
    focus(seat, "browser")
    seat.click(*KEY)
    popup_text(
        seat, "accounts", "Test RP Login", "test-rp-user", bounds=FIRST_ACCOUNT_TEXT
    )
    seat.click(*FIRST_ACCOUNT)
    focus(seat, "enpass-gui")
    prompt = wait_text(seat, "enpass-approval", "PASSWORD SIGN-IN")
    assert origin in seat.text(prompt), prompt
    click_prompt_button(seat, prompt, "Approve", "62x22+768+368", (799, 378))
    focus(seat, "browser")
    check_filled_page(seat)


def real_binary(prebuilt):
    if prebuilt:
        return prebuilt.resolve()
    subprocess.run(
        ["cargo", "build", "--locked", "--bin", "enpass-gui"],
        cwd=ENPASS,
        env=dict(os.environ, CARGO_TARGET_DIR=str(TARGET)),
        check=True,
        timeout=600,
    )
    return TARGET / "debug/enpass-gui"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--fake", action="store_true")
    mode.add_argument("--enpass", type=Path, help="use this prebuilt Enpass GUI")
    args = parser.parse_args()
    enpass = None if args.fake else real_binary(args.enpass)
    server = serve_fixtures()
    origin = f"http://localhost:{server.server_address[1]}"
    try:
        with tempfile.TemporaryDirectory(prefix="browser-logins-home-") as home:
            env = {"RUST_LOG": "browser=debug,warn"}
            if enpass:
                prepare_vault(Path(home))
                env["HOME"] = home
            with Seat(
                [str(args.binary.resolve())], args.out.resolve(), scale=1, env=env
            ) as seat:
                focus(seat, "browser")
                fixture = (
                    "/logins-form.html?escaped" if args.fake else "/logins-form.html"
                )
                check_key(seat, origin, fixture)
                if enpass:
                    check_real(seat, origin, enpass)
                else:
                    check_fake(seat, origin)
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
