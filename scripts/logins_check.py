"""Enpass password fill in the private Wayland seat.

Build: cargo build --release --bins && cargo build --example vpointer
Run with real Enpass: python scripts/logins_check.py target/logins-proof --enpass ../enpass/target/release/enpass-gui
For the installed programs, pass --binary <tree>/bin/browser
--enpass /srv/releases/enpass-gui/current/enpass-gui.
Use a fresh output directory under trusted, non-writable-by-others ancestors.
Run with a fake socket: python scripts/logins_check.py target/logins-fake-proof --fake
Run only the modal regression: python scripts/logins_check.py target/logins-shadow-modal-proof --fake --shadow-modal-only
Run only the one-time code picker: python scripts/logins_check.py target/logins-code-proof --fake --code-only
"""

import argparse
import json
import os
import re
import secrets
import signal
import socket
import socketserver
import struct
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from queue import Queue

from enpass_check import (
    ENPASS,
    PROMPT_REGION,
    TARGET,
    click_prompt_button,
    click_word,
    focus,
    prepare_browser_desktop,
    prepare_vault,
    text_positions,
    wait_prompt,
    wait_text,
)
from layout import (
    ADDRESS_RIGHT,
    PAGE_MIDDLE,
    PAGE_X,
    PAGE_Y,
    ROOT,
    STAR_SIZE,
    STAR_X,
    TOOLBAR_CENTER_Y,
    TOOLBAR_HEIGHT,
    is_menu_face,
)
from links_check import navigate
from PIL import Image
from seat import FIXTURES, Seat, seat_processes, serve_fixtures
from toolbar_check import icon_brightness, ocr

# The key sits just left of the bookmark star; both are one address height - 2 wide.
KEY = (STAR_X - STAR_SIZE, TOOLBAR_CENTER_Y)
POPUP_WIDTH, ACCOUNTS_HEIGHT = 308, 133
POPUP = (
    ADDRESS_RIGHT - POPUP_WIDTH,
    TOOLBAR_HEIGHT,
    ADDRESS_RIGHT,
    TOOLBAR_HEIGHT + ACCOUNTS_HEIGHT,
)
POPUP_MESSAGE = (POPUP[0] + 9, POPUP[1] + 8, POPUP[2] - 9, POPUP[1] + 71)
# The fixture's centered content in the default 1280x720 seat.
SHADOW_MODAL = (480, 222, 1004, 538)
FAKE_PASSWORD = 'fake-rp-secret-"\\-\0🗝'
ACCOUNTS = [
    {"id": "other", "title": "Work account", "username": "work.user"},
    {"id": "rp", "title": "Test RP Login", "username": "test-rp-user"},
]

WITHOUT_PASSWORD = [ACCOUNTS[0], {**ACCOUNTS[1], "has_password": False}]
FAKE_CODE = "012345"
CODE_ACCOUNTS = [
    {**ACCOUNTS[0], "has_code": True},
    {
        "id": "password-only",
        "title": "Password account",
        "username": "password.user",
        "has_code": False,
    },
    {**WITHOUT_PASSWORD[1], "has_code": True},
]


class EnpassRequest(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(12)
        (size,) = struct.unpack("<I", self.rfile.read(4))
        request = json.loads(self.rfile.read(size))
        if request["type"] == "auto_fill":
            self.server.automatic.put(request)
        else:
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
        if request["type"] in ("logins", "picker_logins"):
            if mode == "locked":
                return {"type": "locked"}
            if mode == "error":
                return {"type": "error", "message": "simulated failure"}
            if request["type"] == "picker_logins":
                self.server.ticket = secrets.token_urlsafe(32)
                return {
                    "type": "picker_logins",
                    "accounts": {
                        "passwordless": WITHOUT_PASSWORD,
                        "code": CODE_ACCOUNTS,
                    }.get(mode, ACCOUNTS),
                    "ticket": self.server.ticket,
                }
            return {"type": "logins", "accounts": ACCOUNTS}
        if mode == "code" and request["type"] == "picker_code":
            return {"type": "code", "code": FAKE_CODE}
        if request["type"] == "auto_fill":
            if mode != "automatic":
                return {"type": "denied"}
        else:
            assert request["type"] == "picker_fill" and request["id"] == "rp", request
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
        self.ticket = None
        self.received = Queue()
        self.automatic = Queue()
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


def expect_picker(fake, origin):
    request = fake.received.get(timeout=10)
    assert set(request) == {"type", "origin", "document", "code"}, request
    assert request["type"] == "picker_logins" and request["origin"] == origin, request
    assert isinstance(request["document"], str) and request["document"], request
    assert re.fullmatch(r"[0-9a-fA-F]{8}", request["code"]), request
    return request


def expect_fill(fake, origin, picker, *, kind="picker_fill"):
    return expect_request(
        fake,
        origin,
        kind,
        document=picker["document"],
        id="rp",
        ticket=fake.ticket,
    )


def popup_text(seat, name, *expected, absent=False, bounds=POPUP_MESSAGE):
    deadline = time.monotonic() + 10
    while True:
        image = seat.screenshot(name)
        seen = ocr(image, bounds)
        matches = [text.lower() in seen for text in expected]
        found = not any(matches) if absent else all(matches)
        if found:
            print(f"PASS {name}: {image}; {seen!r}", flush=True)
            return image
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


def inline_field_bounds(seat, image, label):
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
        return left, min(rows), right + 1, max(rows) + 1


def inline_key_center(field):
    _, top, right, bottom = field
    return right - 21, (top + bottom - 1) // 2


def check_inline_key(seat, label, screenshot_name, ready_text):
    field = focus_inline_field(seat, label, screenshot_name, ready_text)
    return inline_key_center(field)


def wait_inline_key(seat, screenshot_name, label, x, y):
    deadline = time.monotonic() + 5
    while True:
        focused = seat.screenshot(f"{screenshot_name}-focused-key")
        with Image.open(focused) as screenshot:
            region = screenshot.convert("RGB").crop((x - 12, y - 12, x + 12, y + 12))
            # The app mark has a violet dot; a dark button or the old key cannot pass.
            if any(
                b > 150 and b - r > 70 and b - g > 60
                for r, g, b in region.get_flattened_data()
            ):
                break
        assert time.monotonic() < deadline, f"no {label} key at {(x, y)}: {focused}"
        time.sleep(0.1)
    print(f"PASS {screenshot_name}: inline key visible in {focused}", flush=True)


def focus_inline_field(seat, label, screenshot_name, ready_text, *, bounds=None):
    name = f"{screenshot_name}-before-focus"
    if bounds is None:
        image = wait_text(seat, name, ready_text)
        field = inline_field_bounds(seat, image, label)
    else:
        image = popup_text(seat, name, ready_text, bounds=bounds)
        crop = seat.out / f"{screenshot_name}-field-region.png"
        with Image.open(image) as screenshot:
            screenshot.crop(bounds).save(crop)
        left, top, right, bottom = inline_field_bounds(seat, crop, label)
        dx, dy = bounds[:2]
        field = left + dx, top + dy, right + dx, bottom + dy
    x, y = inline_key_center(field)
    seat.click(x, y)
    wait_inline_key(seat, screenshot_name, label, x, y)
    return field


def inline_popup_text(seat, name, field, *expected, above=False):
    _, top, right, bottom = field
    edge = top if above else bottom
    y = top - ACCOUNTS_HEIGHT if above else bottom
    bounds = right - POPUP_WIDTH, y, right, y + ACCOUNTS_HEIGHT
    image = popup_text(seat, name, *expected, bounds=bounds)
    # OCR alone can pass even when the panel is shifted. Straddle both edges
    # away from the rounded corner, allowing for the input's rounded border.
    direction = -1 if above else 1
    with Image.open(image) as screenshot:
        pixels = screenshot.convert("RGB")
        for offset in (-6, 6):
            side = pixels.getpixel((right - offset, edge + direction * 46))
            end = pixels.getpixel((right - 64, edge + direction * offset))
            inside = offset > 0
            assert is_menu_face(side) == inside and is_menu_face(end) == inside, (
                f"{image}: expected picker at {bounds} for field {field}; "
                f"offset {offset}: right edge {side}, horizontal edge {end}"
            )
    return image, bounds


def second_account(bounds):
    return bounds[0] + 95, bounds[1] + 96


def select_inline_account(seat, name, field, *, above=False):
    image, bounds = inline_popup_text(seat, name, field, "Test RP Login", above=above)
    check_account_username(image, 1, bounds)
    seat.click(*second_account(bounds))


def check_username(seat, origin, fake, *, above=False):
    navigate(seat, origin + "/logins-username.html")
    suffix = "-above" if above else ""
    ready = "Waiting for credentials" if above else "Username login step"
    field = focus_inline_field(seat, "Email", f"username-inline{suffix}", ready)
    seat.click(*inline_key_center(field))
    expect_request(fake, origin, "logins")
    select_inline_account(seat, f"inline-username-accounts{suffix}", field, above=above)
    wait_text(seat, f"username-only-filled{suffix}", "Username filled only")
    assert fake.received.empty(), "username-only selection requested a password"


def check_automatic(seat, origin, fake):
    fake.mode = "automatic"
    navigate(seat, origin + "/logins-form.html?escaped")
    check_filled_page(seat, "automatic-filled-before-enter")
    request = fake.automatic.get(timeout=5)
    assert request["origin"] == origin and request["document"]
    assert fake.received.empty() and fake.automatic.empty()
    seat.key("Return")
    wait_text(seat, "submitted-on-enter", "Submitted by Enter")
    fake.mode = "available"


def check_combined(seat, origin, fake):
    navigate(seat, origin + "/logins-form.html?escaped")
    field = focus_inline_field(seat, "Username", "combined", "Login fixture")
    seat.click(*inline_key_center(field))
    picker = expect_picker(fake, origin)
    select_inline_account(seat, "combined-accounts", field)
    expect_fill(fake, origin, picker)
    check_filled_page(seat, "combined-filled")


def check_fade_in(seat):
    """The page focuses its field while the field is still invisible. Nothing clicks it."""
    with tempfile.TemporaryDirectory() as directory:
        page = Path(directory) / "logins-fade.html"
        page.write_text(
            (FIXTURES / "logins-username.html")
            .read_text()
            .replace("<input", "<input autofocus")
            .replace("Username login step", "Fade-in login step")
            + """<style>
                @keyframes rise { 0% { opacity: 0 } }
                label { animation: rise 0.42s 0.28s both }
                input { position: fixed; box-sizing: border-box;
                    left: 100px; top: 240px; width: 300px; height: 40px }
            </style>"""
        )
        with serve_fixtures(page.parent) as server:
            navigate(seat, f"http://localhost:{server.server_address[1]}/{page.name}")
            wait_text(seat, "fade-in", "Fade-in login step")
            # The focus ring hides the label from OCR, so the field has a fixed place.
            left, top = PAGE_X + 100, PAGE_Y + 240
            x, y = inline_key_center((left, top, left + 300, top + 40))
            wait_inline_key(seat, "fade-in", "Email", x, y)


def check_inline(seat, origin, fake):
    check_combined(seat, origin, fake)
    check_fade_in(seat)
    check_username(seat, origin, fake)
    # Leave too little space below the field for the two-account list.
    with tempfile.TemporaryDirectory() as directory:
        page = Path(directory) / "logins-username.html"
        page.write_text(
            (FIXTURES / page.name).read_text()
            + "<style>label { position: fixed; bottom: 20px }</style>"
        )
        with serve_fixtures(page.parent) as server:
            check_username(
                seat, f"http://localhost:{server.server_port}", fake, above=True
            )

    check_password(seat, origin, fake, "logins-password.html", "password", "Enter your secret")
    check_password(
        seat,
        origin,
        fake,
        "logins-frame.html",
        "framed-password",
        "Page with a frame",
    )


def check_password(seat, origin, fake, page, name, ready_text):
    navigate(seat, f"{origin}/{page}")
    field = focus_inline_field(seat, "Password", f"{name}-inline", ready_text)
    fake.mode = "approval"
    fake.approved.clear()
    seat.click(*inline_key_center(field))
    picker = expect_picker(fake, origin)
    select_inline_account(seat, f"inline-{name}-accounts", field)
    expect_fill(fake, origin, picker)
    # The progress panel ends above the second row of the account list.
    _, _, right, bottom = field
    progress = (right - POPUP_WIDTH + 8, bottom + 32, right - 8, bottom + 74)
    popup_text(seat, f"inline-{name}-approval", "Filling login", bounds=progress)
    fake.approved.set()
    wait_text(seat, f"{name}-only-filled", "Password filled only")


def check_shadow_modal(seat, origin, fake):
    navigate(seat, origin + "/logins-shadow-modal.html")
    field = focus_inline_field(
        seat, "Email", "shadow-modal", "Waiting for credentials", bounds=SHADOW_MODAL
    )
    assert fake.received.empty(), "field focus opened a picker"
    seat.click(*inline_key_center(field))
    expect_request(fake, origin, "logins")
    select_inline_account(seat, "shadow-modal-accounts", field)
    popup_text(
        seat, "shadow-modal-filled", "Modal username filled only", bounds=SHADOW_MODAL
    )
    assert fake.received.empty(), "modal username selection requested a password"


def check_fill(seat, origin, fake):
    navigate(seat, origin + "/logins-form.html?escaped")
    wait_text(seat, "toolbar-form-ready", "Login fixture")
    seat.click(*KEY)
    picker = expect_picker(fake, origin)
    image = popup_text(
        seat,
        "toolbar-accounts",
        "Work account",
        "Test RP Login",
        bounds=POPUP,
    )
    check_account_username(image, 1)
    seat.click(*second_account(POPUP))
    expect_fill(fake, origin, picker)
    check_filled_page(seat)


def check_without_password(seat, origin, fake):
    """A login without a password fills the username of a form that has both fields."""
    fake.mode = "passwordless"
    page = origin + "/logins-form.html?escaped"
    navigate(seat, page)
    wait_text(seat, "passwordless-ready", "Login fixture")
    seat.click(*KEY)
    expect_picker(fake, origin)
    popup_text(seat, "passwordless-accounts", "No password", bounds=POPUP)
    seat.click(*second_account(POPUP))
    wait_text(seat, "passwordless-toolbar-filled", "Username filled only")

    navigate(seat, page + "&inline")
    field = focus_inline_field(seat, "Password", "passwordless", "Login fixture")
    seat.click(*inline_key_center(field))
    expect_picker(fake, origin)
    select_inline_account(seat, "passwordless-inline-accounts", field)
    wait_text(seat, "passwordless-inline-filled", "Username filled only")
    assert fake.received.empty(), "a login without a password requested one"
    fake.mode = "available"


def check_filled_page(seat, name="filled-visible-only"):
    wait_text(
        seat,
        name,
        "Verified visible fields only and isolated delivery",
    )
    log = (seat.out / "app.log").read_text()
    assert "test-rp-password" not in log and "fake-rp-secret" not in log, (
        "password in log"
    )


def check_cancellation(seat, origin, fake, name, dismiss):
    fake.mode = "hold"
    seat.click(*KEY)
    picker = expect_picker(fake, origin)
    popup_text(seat, f"{name}-accounts", "Test RP Login", bounds=POPUP)
    seat.click(*second_account(POPUP))
    request = expect_fill(fake, origin, picker)
    popup_text(seat, f"{name}-approval", "Filling login", bounds=POPUP)
    dismiss()
    assert fake.cancelled.get(timeout=10) == request
    popup_text(seat, f"{name}-closed", "Enpass logins", absent=True)
    return picker["document"]


def check_code(seat, origin, fake):
    fake.mode = "code"
    navigate(seat, origin + "/logins-code.html")
    field = focus_inline_field(seat, "Code", "code-inline", "Verification step")
    seat.click(*inline_key_center(field))
    picker = expect_picker(fake, origin)
    image, bounds = inline_popup_text(
        seat,
        "code-accounts",
        field,
        "Enpass one-time codes",
        "Work account",
        "Test RP Login",
    )
    assert "password account" not in ocr(image, bounds), image
    seat.click(*second_account(bounds))
    expect_fill(fake, origin, picker, kind="picker_code")
    wait_text(seat, "code-filled", "Verified one-time code")
    assert fake.received.empty() and fake.automatic.empty(), "unexpected Enpass request"
    assert FAKE_CODE not in (seat.out / "app.log").read_text(), "one-time code in log"


def check_fake(seat, origin, *, shadow_modal_only=False, code_only=False):
    seat.enpass_socket.parent.mkdir(parents=True, exist_ok=True)
    with FakeEnpass(seat.enpass_socket) as fake:
        if code_only:
            check_code(seat, origin, fake)
            return
        if shadow_modal_only:
            check_shadow_modal(seat, origin, fake)
            return
        check_automatic(seat, origin, fake)
        check_inline(seat, origin, fake)
        check_without_password(seat, origin, fake)
        check_fill(seat, origin, fake)
        check_cancellation(seat, origin, fake, "escape", lambda: seat.key("Escape"))
        check_cancellation(
            seat, origin, fake, "outside", lambda: seat.click(*PAGE_MIDDLE)
        )
        url = origin + "/logins-form.html?new-document"
        obsolete_document = check_cancellation(
            seat, origin, fake, "navigation", lambda: navigate(seat, url)
        )
        wait_text(seat, "new-document-unfilled", "Waiting for credentials")
        fake.mode = "error"
        seat.click(*KEY)
        expect_picker(fake, origin)
        popup_text(seat, "error", "Cannot load Enpass logins")
        seat.key("Escape")
        fake.mode = "locked"
        seat.click(*KEY)
        replacement = expect_picker(fake, origin)
        assert replacement["document"] != obsolete_document, (
            "navigation reused the document token"
        )
        popup_text(seat, "locked", "Unlock Enpass to see logins")
        seat.key("Escape")
        fake.mode = "available"
        check_shadow_modal(seat, origin, fake)
    seat.click(*KEY)
    popup_text(seat, "no-connection", "Cannot connect to Enpass")


def start_real_enpass(seat, binary):
    seat.run("niri", "msg", "action", "spawn", "--", str(binary))
    focus(seat, "enpass-gui")
    wait_text(seat, "enpass-login", "Enpass Vault")
    deadline = time.monotonic() + 10
    while not seat.enpass_socket.exists():
        assert time.monotonic() < deadline, "Enpass socket did not appear"
        time.sleep(0.1)


def unlock_real_enpass(seat, picker_title="Test RP Login"):
    focus(seat, "browser")
    seat.click(*KEY)
    popup_text(seat, "locked", "Unlock Enpass to see logins")
    # The picker stays open while Enpass is unlocked in its own window.
    focus(seat, "enpass-gui")
    login = wait_text(seat, "enpass-unlock", "Enpass Vault")
    click_word(seat, login, "password")
    seat.type("audit-fixture")
    seat.key("Return")
    wait_text(seat, "enpass-unlocked", "Test RP Login")
    focus(seat, "browser")
    popup_text(seat, "unlocked-return", picker_title, bounds=POPUP)
    seat.key("Escape")


def check_account_username(image, row, bounds=POPUP):
    # This smaller line uses muted text. Read the row, not the page behind it.
    top = bounds[1] + 60 + 48 * row
    assert "test-rp-user" in ocr(
        image, (bounds[0] + 10, top, bounds[0] + 130, top + 18), psm=7
    ), image


def open_real_picker(seat, name):
    seat.click(*KEY)
    image = popup_text(seat, name, "Test RP Login", bounds=POPUP)
    check_account_username(image, 0)
    return image


def select_real_account(seat, image):
    # Select the rendered account title inside the chrome popup, not a page field.
    crop = seat.out / f"{image.stem}-account.png"
    with Image.open(image) as screenshot:
        region = screenshot.crop(POPUP)
        region.resize((region.width * 3, region.height * 3)).save(crop)
    position = seat.find_text(crop, "Test")
    assert position, f"account row not found in {crop}"
    seat.click(POPUP[0] + position[0] // 3, POPUP[1] + position[1] // 3)


def click_enpass_button(seat, prompt, label):
    # The small button can be missed by full-screen OCR; enlarge its screenshot.
    enlarged = seat.out / f"{prompt.stem}-buttons.png"
    scale = 3
    with Image.open(prompt) as screenshot:
        screenshot.resize((screenshot.width * scale, screenshot.height * scale)).save(
            enlarged
        )
    text = seat.text(enlarged)
    assert label in text, f"missing {label!r}: {enlarged}"
    word = label.split()[0]
    position = seat.find_text(enlarged, word)
    assert position, f"{word!r} not located in {enlarged}"
    seat.click(position[0] // scale, position[1] // scale)


def fixture_picker_code(seat, origin):
    # Browser keeps one comparison code for its lifetime. Query the synthetic
    # fixture before starting Enpass, without selecting or filling an account.
    seat.enpass_socket.parent.parent.mkdir(mode=0o700, exist_ok=True)
    seat.enpass_socket.parent.mkdir(mode=0o700, exist_ok=True)
    with FakeEnpass(seat.enpass_socket) as fake:
        seat.click(*KEY)
        request = expect_picker(fake, origin)
        popup_text(seat, "fixture-picker", "Test RP Login", bounds=POPUP)
        seat.key("Escape")
        return request["code"].lower()


def check_pairing(seat, origin, name, code):
    image = open_real_picker(seat, f"{name}-browser-code")
    if "browser code:" not in ocr(image, POPUP):
        raise AssertionError(f"Missing Browser code label in {image}")
    select_real_account(seat, image)
    prompt = wait_prompt(
        seat, f"{name}-enpass-prompt", origin, "PAIR BROWSER", code=code
    )
    (deny,) = text_positions(prompt, "Deny", PROMPT_REGION)
    y = deny[1] - 53
    click_prompt_button(seat, prompt, "Pair and fill", f"85x22+747+{y - 11}", (790, y))
    focus(seat, "browser")
    check_filled_page(seat, f"{name}-paired-and-filled")


def check_paired_fill(seat, origin):
    navigate(seat, origin + "/logins-form.html?paired")
    wait_text(seat, "paired-new-document", "Waiting for credentials")
    image = open_real_picker(seat, "paired-second-picker")
    select_real_account(seat, image)
    # Do not focus Enpass or provide any approval. Only a completed page fill counts.
    check_filled_page(seat, "paired-second-fill-without-approval")
    focus(seat, "enpass-gui")
    image = wait_text(seat, "paired-no-prompt", "Test RP Login")
    text = seat.text(image).upper()
    assert "PAIR BROWSER" not in text and "PASSWORD SIGN-IN" not in text, image
    focus(seat, "browser")


def check_real_cancellation(seat, origin):
    navigate(seat, origin + "/logins-form.html?cancelled")
    wait_text(seat, "cancel-unfilled", "Waiting for credentials")
    open_real_picker(seat, "cancel-picker")
    seat.key("Escape")
    popup_text(seat, "paired-picker-cancelled", "Enpass logins", absent=True)
    wait_text(seat, "cancel-still-unfilled", "Waiting for credentials")
    open_real_picker(seat, "replacement-picker")
    navigate(seat, origin + "/logins-form.html?replacement")
    popup_text(seat, "replacement-picker-closed", "Enpass logins", absent=True)
    wait_text(seat, "replacement-unfilled", "Waiting for credentials")


def check_legacy_approval(seat, origin):
    # Exercise the documented ordinary protocol against this seat's synthetic
    # vault only. Pairing must not make a separate client's ordinary fill silent.
    assert seat.enpass_socket == seat.out / "state/enpass-gui/socket"
    assert seat.env["XDG_STATE_HOME"] == str(seat.out / "state")

    def connect(request):
        client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        client.settimeout(10)
        client.connect(str(seat.enpass_socket))
        data = json.dumps(request).encode()
        client.sendall(struct.pack("<I", len(data)) + data)
        return client

    def reply(client):
        with client.makefile("rb") as stream:
            (size,) = struct.unpack("<I", stream.read(4))
            return json.loads(stream.read(size))

    # Same UID and correct origin, but this process is not the paired browser.
    for request in (
        {
            "type": "picker_logins",
            "origin": origin,
            "document": "test-document",
            "code": "1234abcd",
        },
        {
            "type": "picker_fill",
            "origin": origin,
            "document": "test-document",
            "ticket": "unissued",
            "id": "rp",
        },
    ):
        with connect(request) as client:
            rejected = reply(client)
        assert rejected.get("type") == "error" and not {
            "accounts",
            "ticket",
            "password",
        }.intersection(rejected)
    print(
        "PASS unpaired same-user client cannot use browser picker messages", flush=True
    )
    with connect({"type": "logins", "origin": origin}) as client:
        result = reply(client)
    assert result["type"] == "logins"
    accounts = result["accounts"]
    assert all(set(account) == {"id", "title", "username"} for account in accounts)
    account = next(
        account for account in accounts if account["username"] == "test-rp-user"
    )
    with connect({"type": "password", "origin": origin, "id": account["id"]}) as client:
        focus(seat, "enpass-gui")
        prompt = wait_text(
            seat, "unrelated-request-requires-approval", "PASSWORD SIGN-IN"
        )
        assert origin in seat.text(prompt), prompt
        click_enpass_button(seat, prompt, "Deny")
        assert reply(client) == {"type": "denied"}, "ordinary request was not denied"
    focus(seat, "browser")
    wait_text(
        seat, "unrelated-request-left-document-unfilled", "Waiting for credentials"
    )


def restart_private_enpass(seat, binary):
    pids = [
        pid
        for pid in seat_processes(seat.runtime)
        if Path(f"/proc/{pid}/exe").resolve() == binary.resolve()
    ]
    assert len(pids) == 1, f"expected one private Enpass process, got {pids}"
    os.kill(pids[0], signal.SIGTERM)
    deadline = time.monotonic() + 10
    while pids[0] in seat_processes(seat.runtime):
        assert time.monotonic() < deadline, "private Enpass did not exit"
        time.sleep(0.1)
    start_real_enpass(seat, binary)
    unlock_real_enpass(seat)


def check_real(seat, origin, binary):
    seat.click(*KEY)
    popup_text(seat, "no-connection", "Cannot connect to Enpass")
    seat.key("Escape")
    code = fixture_picker_code(seat, origin)
    start_real_enpass(seat, binary)
    unlock_real_enpass(seat)
    focus(seat, "browser")
    check_pairing(seat, origin, "first-picker", code)
    check_paired_fill(seat, origin)
    check_real_cancellation(seat, origin)
    restart_private_enpass(seat, binary)
    focus(seat, "browser")
    check_paired_fill(seat, origin)
    navigate(seat, origin + "/logins-form.html?legacy")
    wait_text(seat, "legacy-document-unfilled", "Waiting for credentials")
    check_legacy_approval(seat, origin)


def real_binary(prebuilt):
    if prebuilt:
        return prebuilt.resolve()
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--bin", "enpass-gui"],
        cwd=ENPASS,
        env=dict(os.environ, CARGO_TARGET_DIR=str(TARGET)),
        check=True,
        timeout=600,
    )
    return TARGET / "release/enpass-gui"


def picker_command(out, binary):
    # Preserve the literal path: resolving a symlink would mask a rejected install.
    binary = binary.absolute()
    command = [str(binary)]
    if binary.parent.name == "bin":
        lib = binary.parent.parent / "halcyon/lib"
        if not (lib / "libWPEWebKit-2.0.so.1").is_file():
            raise FileNotFoundError(f"Missing installed Halcyon engine in {lib}")
        command = ["env", f"LD_LIBRARY_PATH={lib}", *command]
    prepare_browser_desktop(out, binary)
    return command


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--fake", action="store_true")
    mode.add_argument("--enpass", type=Path, help="use this prebuilt Enpass GUI")
    focused = parser.add_mutually_exclusive_group()
    focused.add_argument(
        "--shadow-modal-only", action="store_true", help="run only with --fake"
    )
    focused.add_argument(
        "--code-only", action="store_true", help="run only with --fake"
    )
    args = parser.parse_args()
    if args.shadow_modal_only and not args.fake:
        parser.error("--shadow-modal-only requires --fake")
    if args.code_only and not args.fake:
        parser.error("--code-only requires --fake")
    out = args.out.resolve()
    assert not out.exists() or not any(out.iterdir()), (
        "use a fresh private seat output directory"
    )
    enpass = None if args.fake else real_binary(args.enpass)
    app = picker_command(out, args.binary) if enpass else [str(args.binary.resolve())]
    server = serve_fixtures()
    origin = f"http://localhost:{server.server_address[1]}"
    try:
        with tempfile.TemporaryDirectory(prefix="browser-logins-home-") as home:
            env = {"RUST_LOG": "browser=debug,warn", "HOME": home}
            if enpass:
                prepare_vault(Path(home))
            with Seat(app, out, scale=1, env=env) as seat:
                focus(seat, "browser")
                if not (args.shadow_modal_only or args.code_only):
                    fixture = (
                        "/logins-form.html?escaped"
                        if args.fake
                        else "/logins-form.html"
                    )
                    check_key(seat, origin, fixture)
                if enpass:
                    check_real(seat, origin, enpass)
                else:
                    check_fake(
                        seat,
                        origin,
                        shadow_modal_only=args.shadow_modal_only,
                        code_only=args.code_only,
                    )
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
