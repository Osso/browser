"""Check real webpage copy, paste and context menus on an isolated Wayland seat.

Run: python scripts/web_edit_check.py OUT [--binary PATH] [--renderer pixman]
Requires the existing browser binary, debug vpointer example and wl-clipboard.
Each case uses a fresh profile, synthetic clipboard, and local HTML fixture.
"""

import argparse
import json
import subprocess
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import urlencode
from uuid import uuid4

from layout import PAGE_X, SCREEN_HEIGHT, SCREEN_WIDTH, page_point
from links_check import navigate
from PIL import Image, ImageChops
from seat import ROOT, RangeHandler, Seat, serve_fixtures
from sidebar_check import words

CASES = {
    "keyboard": "Cedar line one\nBirch line two",
    "menu": "Maple menu text",
    "suppressed": "Willow blocked menu",
    "canceled": "Aspen canceled keyboard paste",
    "copy": "Juniper page text",
    "canceled-copy": "Juniper page text",
    "button-copy": "Website copy sample",
    "button-write": "Website rich copy sample",
    "button-exec": "Website legacy copy sample",
    "button-exec-handler": "Website copy handler sample",
    "button-exec-canceled": "Website canceled copy sample",
    "button-delayed": "Website delayed copy sample",
}
UNRELATED_CLIPBOARD = "Unrelated clipboard text"
FIELD = page_point(100, 136)
# Read the three editing rows, not the bright page behind the dark popup.
MENU_REGION = (*FIELD, 150, 78)


class Handler(RangeHandler):
    def do_POST(self):
        if self.path != "/web-edit-state":
            self.send_error(404)
            return
        state = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with self.server.state_lock:
            previous = self.server.states.get(state["mode"])
            if previous is None or len(state["events"]) >= len(previous["events"]):
                self.server.states[state["mode"]] = state
        self.send_response(204)
        self.end_headers()


def wait_for(predicate, description, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.15)
    raise AssertionError(f"timed out: {description}")


@contextmanager
def clipboard(seat, text):
    # Explicit private runtime/display, with the owner kept alive for requests.
    env = dict(seat.env)
    env.pop("WAYLAND_SOCKET", None)
    with (seat.out / "clipboard.log").open("w") as log:
        owner = subprocess.Popen(
            ["wl-copy", "--foreground", "--type", "text/plain", text],
            env=env,
            stdout=log,
            stderr=log,
        )
        try:

            def offered():
                if owner.poll() is not None:
                    raise RuntimeError(
                        f"wl-copy exited {owner.returncode}; see clipboard.log"
                    )
                return clipboard_matches(seat, text)

            wait_for(offered, "exact private clipboard content")
            yield
        finally:
            if owner.poll() is None:
                owner.terminate()
                owner.wait(timeout=3)


def event(state, kind, *, trusted=True, **fields):
    return any(
        e["type"] == kind
        and e["trusted"] == trusted
        and all(e.get(key) == value for key, value in fields.items())
        for e in state.get("events", [])
    )


def pasted(state, text):
    return (
        state.get("value") == text
        and event(state, "paste", clipboard=text)
        and event(state, "input", inputType="insertFromPaste")
    )


def paste_position(seat):
    image = seat.screenshot("context-menu")
    entries = words(image, MENU_REGION, factor=3, psm=6)
    (seat.out / "menu-ocr.json").write_text(json.dumps(entries, indent=2))
    matches = [(x + 8, y) for label, x, y in entries if label == "Paste"]
    return matches[0] if len(matches) == 1 else None


def unchanged_page(before, after):
    # A focused field's caret may blink. Compare the blank area below it,
    # where a menu anchored at the field would extend.
    box = (PAGE_X, page_point(0, 175)[1], SCREEN_WIDTH - 8, SCREEN_HEIGHT - 8)
    with Image.open(before) as first, Image.open(after) as second:
        return (
            ImageChops.difference(
                first.crop(box).convert("RGB"), second.crop(box).convert("RGB")
            ).getbbox()
            is None
        )


def clipboard_matches(seat, text):
    env = dict(seat.env)
    env.pop("WAYLAND_SOCKET", None)
    result = subprocess.run(
        ["wl-paste", "--no-newline"],
        env=env,
        check=False,
        capture_output=True,
        text=True,
        timeout=3,
    )
    return result.returncode == 0 and result.stdout == text


def check_copy_case(seat, mode, text, state):
    assert state().get("value") == text, state()
    canceled = mode == "canceled-copy"
    expected = UNRELATED_CLIPBOARD if canceled else text
    with clipboard(seat, UNRELATED_CLIPBOARD):
        seat.key("a", ("ctrl",))
        seat.key("c", ("ctrl",))
        wait_for(
            lambda: event(state(), "copy", prevented=canceled),
            "trusted copy event with expected cancellation",
        )
        wait_for(lambda: clipboard_matches(seat, expected), "exact system clipboard")
        # Remove the selected source before pasting to prove actual insertion.
        seat.key("BackSpace")
        wait_for(lambda: state().get("value") == "", "selected source removed")
        assert clipboard_matches(seat, expected), (
            "system clipboard changed before paste"
        )
        seat.key("v", ("ctrl",))
        wait_for(
            lambda: pasted(state(), expected),
            "exact value and trusted paste/input events",
        )
        assert clipboard_matches(seat, expected), "system clipboard changed after paste"


def require_unchanged_clipboard(seat, marker):
    # Allow time for asynchronous delivery after the fixture reports both attempts.
    deadline = time.monotonic() + 1
    while time.monotonic() < deadline:
        assert clipboard_matches(seat, marker), (
            "an unauthorized or canceled copy changed the private clipboard"
        )
        time.sleep(0.15)


def check_button_copy(seat, mode, url, text, state):
    nonce = uuid4().hex
    programmatic, first, retry = (
        f"{text} {nonce} {attempt}" for attempt in ("programmatic", "first", "retry")
    )
    query = urlencode({"token": (programmatic, first, retry)}, doseq=True)
    marker = f"Prior clipboard {nonce} programmatic"
    with clipboard(seat, marker):
        navigate(seat, f"{url}&{query}")
        wait_for(
            lambda: event(state(), "click", trusted=False, copyToken=programmatic),
            "untrusted programmatic click and forged message probe",
        )
        require_unchanged_clipboard(seat, marker)

    for attempt, token in (("first", first), ("retry", retry)):
        prior = f"Prior clipboard {nonce} {attempt}"
        with clipboard(seat, prior):
            seat.click(*FIELD)
            if mode == "button-exec-canceled" and attempt == "retry":
                wait_for(
                    lambda: event(state(), "click", copyToken=token),
                    "canceled copy completed",
                )
                require_unchanged_clipboard(seat, prior)
                continue
            wait_for(
                lambda: event(state(), "click", copyToken=token, copyResult="copied"),
                f"trusted {attempt} click completed its clipboard write",
            )
            wait_for(
                lambda: clipboard_matches(seat, token),
                f"exact private clipboard text after {attempt} click",
            )


def check_case(seat, mode, text, state):
    wait_for(lambda: state(), "fixture reports initial state")
    seat.click(*FIELD)
    wait_for(lambda: state().get("focused"), "editing field has DOM focus")
    if mode in ("copy", "canceled-copy"):
        check_copy_case(seat, mode, text, state)
        return
    with clipboard(seat, text):
        if mode in ("keyboard", "canceled"):
            seat.key("v", ("ctrl",))
            if mode == "canceled":
                wait_for(
                    lambda: event(state(), "keydown", key="v", prevented=True),
                    "canceled Ctrl+V",
                )
                # The next physical key is a barrier for queued keyboard input.
                seat.key("a")
                wait_for(
                    lambda: state().get("value") == "a",
                    "following key inserted without paste",
                )
                assert not event(state(), "paste"), state()
                return
        else:
            before = seat.screenshot("before-context")
            seat.click(*FIELD, button="right")
            if mode == "menu":
                # Prove a visible Paste entry, then click that actual location.
                point = wait_for(
                    lambda: paste_position(seat), "visible Paste menu entry"
                )
                seat.click(*point)
            else:
                wait_for(
                    lambda: event(state(), "contextmenu", prevented=True),
                    "trusted contextmenu with preventDefault",
                )
                time.sleep(0.5)
                after = seat.screenshot("suppressed-context")
                assert unchanged_page(before, after), (
                    "context menu appeared despite preventDefault"
                )
                assert not event(state(), "paste") and state().get("value") == "", (
                    state()
                )
                return
        wait_for(
            lambda: pasted(state(), text), "exact value and trusted paste/input events"
        )


def run_case(binary, out, server, mode, text, renderer):
    out.mkdir()
    home = out / "home"
    home.mkdir()

    def state():
        with server.state_lock:
            return server.states.get(mode, {})

    try:
        with Seat(
            [str(binary)], out, renderer=renderer, scale=1, env={"HOME": str(home)}
        ) as seat:
            seat.wait_for_window("browser")
            url = f"http://127.0.0.1:{server.server_port}/web-edit.html?case={mode}"
            try:
                if mode.startswith("button-"):
                    check_button_copy(seat, mode, url, text, state)
                else:
                    navigate(seat, url)
                    check_case(seat, mode, text, state)
            finally:
                seat.screenshot("final")
    finally:
        (out / "dom.json").write_text(json.dumps(state(), indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--renderer", choices=("gles2", "pixman"), default="gles2")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    failures = []
    with serve_fixtures(handler=Handler) as server:
        server.states = {}
        server.state_lock = threading.Lock()
        for mode, text in CASES.items():
            if args.case and mode != args.case:
                continue
            try:
                run_case(
                    args.binary.resolve(), out / mode, server, mode, text, args.renderer
                )
            except (
                AssertionError,
                RuntimeError,
                subprocess.SubprocessError,
            ) as error:
                failures.append(mode)
                print(
                    f"FAIL {mode}: {error}; DOM={server.states.get(mode)}",
                    flush=True,
                )
            else:
                print(f"PASS {mode}: DOM={server.states.get(mode)}", flush=True)
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
