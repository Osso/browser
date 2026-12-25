"""Exercise the USB WebAuthn path with a synthetic libfido2 device.

Run after `cargo build --release`:
    python scripts/security_key_check.py /tmp/security-key-proof

The interposer replaces libfido2 discovery and open calls. It never calls the
host's device discovery APIs. The browser and dialogs run in scripts/seat.py's
private Wayland seat.
"""

import argparse
import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.request import urlopen

from enpass_check import (
    chooser_code_failed,
    chooser_problems,
    chooser_text,
    click_chooser_label,
    require_browser_chooser_window,
)
from layout import ROOT
from links_check import navigate
from seat import Seat

FIXTURE = Path(__file__).resolve().parent / "fixtures/security-key"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
RP = FIXTURE / "rp.js"


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def build_interposer():
    compiler = os.environ.get("CC", "cc")
    output_dir = TARGET / "security-key-fixture"
    output_dir.mkdir(parents=True, exist_ok=True)
    output = output_dir / "libfido2_mock.so"
    self_test = output_dir / "libfido2_mock_self_test"
    subprocess.run(
        [
            compiler,
            "-shared",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wl,-z,defs",
            str(FIXTURE / "libfido2_mock.c"),
            "-o",
            str(output),
            "-lfido2",
            "-lcrypto",
        ],
        check=True,
        timeout=60,
    )
    subprocess.run(
        [
            compiler,
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wl,-z,defs",
            str(FIXTURE / "self_test.c"),
            "-o",
            str(self_test),
            "-lfido2",
            "-lcrypto",
        ],
        check=True,
        timeout=60,
    )
    return output, self_test


def start_rp(out, origin, private_key, public_key):
    port = int(origin.rsplit(":", 1)[1])
    log = out / "rp.log"
    output = log.open("w")
    process = subprocess.Popen(
        ["node", str(RP)],
        env=dict(
            os.environ,
            BROWSER_SECURITY_KEY_ORIGIN=origin,
            BROWSER_SECURITY_KEY_PRIVATE_KEY=str(private_key),
            BROWSER_SECURITY_KEY_PUBLIC_KEY=str(public_key),
            PORT=str(port),
        ),
        stdout=output,
        stderr=subprocess.STDOUT,
    )
    deadline = time.monotonic() + 10
    try:
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError(f"test RP exited: {log.read_text()}")
            if f"security-key RP on {port}" in log.read_text():
                with urlopen(origin, timeout=2) as response:
                    if response.status != 200:
                        raise RuntimeError(f"test RP returned HTTP {response.status}")
                return process, output, log
            time.sleep(0.1)
        raise RuntimeError(f"test RP did not start: {log.read_text()}")
    except BaseException:
        process.terminate()
        process.wait(timeout=5)
        output.close()
        raise


def windows(seat):
    return json.loads(seat.run("niri", "msg", "--json", "windows"))


def focus_window(seat, title, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        matches = [window for window in windows(seat) if window.get("title") == title]
        if len(matches) == 1:
            seat.run(
                "niri", "msg", "action", "focus-window", "--id", str(matches[0]["id"])
            )
            time.sleep(0.25)
            return
        time.sleep(0.1)
    raise AssertionError(f"window {title!r} not found: {windows(seat)}")


def focus_app(seat, app_id, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        matches = [window for window in windows(seat) if window.get("app_id") == app_id]
        if len(matches) == 1:
            seat.run(
                "niri", "msg", "action", "focus-window", "--id", str(matches[0]["id"])
            )
            time.sleep(0.25)
            return
        time.sleep(0.1)
    raise AssertionError(f"app {app_id!r} not found: {windows(seat)}")


def wait_page(seat, name, expected, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        image = seat.screenshot(name)
        text = seat.text(image)
        if expected.lower() in text.lower():
            print(f"PASS {name}: {expected}", flush=True)
            return image
        time.sleep(0.2)
    raise AssertionError(f"{name}: expected {expected!r}; got {text!r} in {image}")


def click_text(seat, image, word):
    point = seat.find_text(image, word)
    if point is None:
        raise AssertionError(f"{word!r} not found in {image}: {seat.text(image)}")
    seat.click(*point)


def wait_dialog(seat, title, expected, name, timeout=10):
    deadline = time.monotonic() + timeout
    text = "dialog not found"
    while time.monotonic() < deadline:
        found = [window for window in windows(seat) if window.get("title") == title]
        if len(found) == 1:
            focus_window(seat, title)
            image = seat.screenshot(name)
            text = seat.text(image)
            reading = "".join(text.lower().split())
            missing = [
                value
                for value in expected
                if "".join(value.lower().split()) not in reading
            ]
            if not missing:
                print(f"PASS {name}: {', '.join(expected)}", flush=True)
                return image
        time.sleep(0.2)
    raise AssertionError(f"{title!r}: expected {expected!r}; got {text!r}")


def wait_chooser(seat, name, origin, timeout=10):
    focus_app(seat, "browser")
    deadline = time.monotonic() + timeout
    problems = ["provider chooser not found"]
    image = None
    text = ""
    while time.monotonic() < deadline:
        require_browser_chooser_window(seat)
        image = seat.screenshot(name)
        text = chooser_text(image)
        # USB never sends the code, so only its label matters here. enpass_check
        # compares the digits, which OCR can misread.
        problems = [
            problem
            for problem in chooser_problems(text, origin)[0]
            if not problem.startswith("Invalid Browser code")
        ]
        if not problems:
            print(f"PASS {name}: {image}", flush=True)
            return image
        if chooser_code_failed(problems):
            break
        time.sleep(0.2)
    raise AssertionError(
        f"{name}: in-window provider chooser not visible in Browser window: "
        f"{'; '.join(problems)}; {image}\n{text!r}"
    )


def request_assertion(seat, page, chooser_name, origin):
    focus_app(seat, "browser")
    click_text(seat, page, "Start")
    return wait_chooser(seat, chooser_name, origin)


def verified_count(log):
    return sum(line.startswith("VERIFIED ") for line in log.read_text().splitlines())


def check_success(seat, origin, log, page, prefix=""):
    before = verified_count(log)
    chooser = request_assertion(seat, page, prefix + "usb-chooser", origin)
    click_chooser_label(seat, chooser, "USB security key")
    wait_dialog(seat, "Security key", ["touch it"], prefix + "usb-prompt")
    (seat.out / "touch").touch()
    focus_app(seat, "browser")
    page = wait_page(seat, prefix + "assertion-verified", "VERIFIED")
    if verified_count(log) != before + 1:
        raise AssertionError(
            f"RP did not verify exactly one assertion:\n{log.read_text()}"
        )
    return page


def check_cancellations(seat, page, origin, log):
    chooser = request_assertion(seat, page, "cancel-chooser", origin)
    before = verified_count(log)
    click_chooser_label(seat, chooser, "Cancel")
    page = wait_page(seat, "chooser-cancelled", "NotAllowedError")
    if verified_count(log) != before:
        raise AssertionError(
            f"chooser cancellation produced an assertion:\n{log.read_text()}"
        )

    (seat.out / "touch").unlink()
    chooser = request_assertion(seat, page, "cancel-usb-chooser", origin)
    click_chooser_label(seat, chooser, "USB security key")
    wait_dialog(seat, "Security key", ["touch it"], "cancel-usb-prompt")
    before = verified_count(log)
    seat.key("Escape")
    page = wait_page(seat, "usb-cancelled", "NotAllowedError")
    if verified_count(log) != before:
        raise AssertionError(
            f"USB cancellation produced an assertion:\n{log.read_text()}"
        )
    return page


def check_registration(seat, page, origin, log, mock_log):
    focus_app(seat, "browser")
    click_text(seat, page, "Register")
    chooser = wait_page(seat, "registration-chooser", "Save a passkey")
    click_chooser_label(seat, chooser, "USB security key")
    wait_dialog(seat, "Security key", ["touch it"], "registration-prompt")
    touch = seat.out / "touch"
    touch.touch()
    focus_app(seat, "browser")
    page = wait_page(seat, "registration-accepted", "REGISTERED")
    if mock_log.read_text().splitlines().count("make_cred") != 1:
        raise AssertionError(f"expected one USB registration:\n{mock_log.read_text()}")
    touch.unlink()
    check_success(seat, origin, log, page, "registered-")
    if "VERIFIED registered" not in log.read_text():
        raise AssertionError(f"RP did not use the registered key:\n{log.read_text()}")


def check_u2f_key(seat, origin, log):
    """A key from an older U2F registration knows the site only by its AppID."""
    focus_app(seat, "browser")
    navigate(seat, origin + "/framed")
    page = wait_page(seat, "framed-ready", "Start")
    (seat.out / "touch").unlink(missing_ok=True)
    check_success(seat, origin, log, page, "framed-appid-")
    assert "VERIFIED AppID" in log.read_text(), log.read_text()

    page = wait_page(seat, "framed-register-ready", "Register")
    (seat.out / "touch").unlink()
    click_text(seat, page, "Register")
    chooser = wait_page(seat, "framed-registration-chooser", "Save a passkey")
    click_chooser_label(seat, chooser, "USB security key")
    wait_dialog(seat, "Security key", ["touch it"], "framed-exclude-prompt")
    (seat.out / "touch").touch()
    focus_app(seat, "browser")
    wait_page(seat, "framed-excluded", "InvalidStateError")

    navigate(seat, origin + "/?u2f")
    page = wait_page(seat, "u2f-ready", "Start")
    chooser = request_assertion(seat, page, "u2f-chooser", origin)
    click_chooser_label(seat, chooser, "USB security key")
    wait_page(seat, "u2f-rejected", "NotAllowedError")
    wait_page(seat, "u2f-notice", "Passkey not found")


def check_discoverable_pin(seat, origin, log, mock_log):
    focus_app(seat, "browser")
    navigate(seat, origin + "/?discoverable")
    page = wait_page(seat, "rp-ready", "Start")
    before = verified_count(log)
    attempts = mock_log.read_text().splitlines().count("get_assert")
    chooser = request_assertion(seat, page, "pin-chooser", origin)
    click_chooser_label(seat, chooser, "USB security key")
    wait_dialog(seat, "Security key PIN", [origin], "pin-required")
    seat.type("123456")  # Synthetic key only.
    seat.key("Return")
    wait_dialog(seat, "Security key", ["touch it"], "pin-touch")
    (seat.out / "touch").touch()
    focus_app(seat, "browser")
    wait_page(seat, "pin-verified", "VERIFIED")
    calls = mock_log.read_text().splitlines()
    assert calls.count("get_assert") == attempts + 1, calls
    assert calls.count("discoverable_pin") == 1, calls
    assert verified_count(log) == before + 1, "expected one verified PIN assertion"


def check_mock_calls(path):
    calls = path.read_text().splitlines() if path.exists() else []
    required = {"manifest", "set_up", "set_uv", "allow_cred", "get_assert"}
    missing = required.difference(calls)
    if missing or not ({"open", "open_with_info"} & set(calls)):
        raise AssertionError(
            f"mock interposer did not handle discovery/open/assertion: {calls}"
        )
    if calls.count("cancel") != 1:
        raise AssertionError(f"expected one cancelled USB touch request: {calls}")
    if "real_enumeration" in calls:
        raise AssertionError(f"real device enumeration was attempted: {calls}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    binary = args.binary.resolve()
    if not binary.is_file() or binary.parent.name != "release":
        raise FileNotFoundError(f"canonical release browser binary not found: {binary}")
    helper = binary.with_name("browser-security-key")
    if not helper.is_file():
        raise FileNotFoundError(f"release security-key helper not found: {helper}")
    if shutil.which("node") is None:
        raise RuntimeError("node is required to run the local test RP")
    out.mkdir(parents=True, exist_ok=True)

    interposer, self_test = build_interposer()
    port = free_port()
    origin = f"http://localhost:{port}"
    private_key = out / "fixture-key.pem"
    public_key = out / "fixture-public.pem"
    mock_log = out / "mock.log"
    mock_log.write_text("")
    rp_process, rp_output, rp_log = start_rp(out, origin, private_key, public_key)
    try:
        fixture_env = dict(
            os.environ,
            LD_PRELOAD=str(interposer),
            BROWSER_SECURITY_KEY_PRIVATE_KEY=str(private_key),
            BROWSER_SECURITY_KEY_PUBLIC_KEY=str(public_key),
            BROWSER_SECURITY_KEY_FIXTURE_LOG=str(mock_log),
        )
        subprocess.run([str(self_test)], env=fixture_env, check=True, timeout=15)
        mock_log.write_text("")
        with tempfile.TemporaryDirectory(prefix="browser-security-key-home-") as home:
            env = {
                "HOME": home,
                "BROWSER_SECURITY_KEY_TOUCH": str(out / "touch"),
                "RUST_LOG": "browser=debug,warn",
                "LD_PRELOAD": str(interposer),
                "BROWSER_SECURITY_KEY_PRIVATE_KEY": str(private_key),
                "BROWSER_SECURITY_KEY_PUBLIC_KEY": str(public_key),
                "BROWSER_SECURITY_KEY_FIXTURE_LOG": str(mock_log),
            }
            with Seat([str(binary)], out, scale=1, env=env) as seat:
                focus_app(seat, "browser")
                navigate(seat, origin + "/")
                page = wait_page(seat, "rp-ready", "Start")
                page = check_success(seat, origin, rp_log, page)
                page = check_cancellations(seat, page, origin, rp_log)
                check_registration(seat, page, origin, rp_log, mock_log)
                check_u2f_key(seat, origin, rp_log)
            app_log = (out / "app.log").read_text()
            for outcome in ("signed in with the AppID", "no credential"):
                assert f"USB security key: {outcome}" in app_log, outcome
            pin_out = out / "pin"
            env["BROWSER_SECURITY_KEY_PIN_ONLY"] = "1"
            env["BROWSER_SECURITY_KEY_TOUCH"] = str(pin_out / "touch")
            with Seat([str(binary)], pin_out, scale=1, env=env) as seat:
                check_discoverable_pin(seat, origin, rp_log, mock_log)
        check_mock_calls(mock_log)
        if "REJECTED " in rp_log.read_text():
            raise AssertionError(f"local RP rejected a ceremony:\n{rp_log.read_text()}")
        print(f"PASS all security-key checks; evidence: {out}", flush=True)
    finally:
        rp_process.terminate()
        rp_process.wait(timeout=5)
        rp_output.close()


if __name__ == "__main__":
    main()
