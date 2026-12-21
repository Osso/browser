"""Drive the Google sign-in UI on a disposable seat. The owner approves in Enpass.

python scripts/google_enpass_seat.py ACCOUNT
No automation on the user's compositor. Never unlock Enpass, read a password,
handle a CAPTCHA, or choose a different verification method.
"""

import argparse
import json
import os
import subprocess
from pathlib import Path
import tempfile
import time
from urllib.parse import urlsplit

from PIL import Image, ImageOps
from enpass_check import (
    chooser_problems,
    choose_enpass,
    focus,
    require_browser_chooser_window,
)
from google_passkey_check import ROOT, START, RECEIPT, reached_settings
from links_check import navigate
from logins_check import KEY
from seat import Seat

GOOGLE_ORIGIN = "https://accounts.google.com"


def wait_for(predicate, message, seconds=25):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.3)
    raise RuntimeError(message)


def page(seat):
    return seat.text(seat.screenshot("current")).lower()


def require_google(session):
    wait_for(
        lambda: at_google_origin(session),
        "Not on the expected Google sign-in origin.",
        8,
    )


def at_google_origin(session):
    if not session.is_file():
        return False
    data = json.loads(session.read_text())["windows"]
    active = [
        tab
        for window in data
        for tab in window["tabs"]
        if tab["id"] == window["active_tab"]
    ]
    return (
        len(active) == 1
        and urlsplit(active[0]["url"]).netloc == "accounts.google.com"
        and active[0]["url"].startswith("https://")
    )


def account_position(crop, account):
    data = subprocess.check_output(
        ["tesseract", str(crop), "stdout", "--psm", "6", "tsv"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    for line in data.splitlines()[1:]:
        cols = line.split("\t")
        if len(cols) == 12 and cols[11].strip("()").casefold() == account.casefold():
            x, y, w, h = map(int, cols[6:10])
            return x + w // 2, y + h // 2
    return None


def select_account(seat, account):
    # Inspect just the native picker on this scale-1, 1280x720 seat. Do not log account metadata.
    bounds = (960, 42, 1274, 363)
    crop = seat.out / "picker-rows.png"
    for _ in range(12):
        with Image.open(seat.screenshot("current")) as screen:
            region = screen.crop(bounds).convert("L")
            ImageOps.autocontrast(region).resize(
                (region.width * 2, region.height * 2)
            ).save(crop)
        point = account_position(crop, account)
        if point:
            seat.click(bounds[0] + point[0] // 2, bounds[1] + point[1] // 2)
            return
        if "unlock enpass" in seat.text(crop).lower():
            raise RuntimeError("Enpass is locked; unlock it in its own window.")
        seat.move(1150, 170)
        seat.scroll(3)
        time.sleep(0.25)
    raise RuntimeError(
        "The requested account could not be identified in the native picker. No credential selected."
    )


def chooser_visible(seat):
    require_browser_chooser_window(seat)
    image = seat.screenshot("chooser-current")
    problems, _ = chooser_problems(seat.text(image), GOOGLE_ORIGIN)
    return not problems


def google_step(text):
    # Report a known screen, never OCR text that can contain identifiers or codes.
    text = " ".join(text.lower().split())
    for marker, step in (
        ("there was a problem", "Google displayed “There was a problem.”"),
        ("wrong password", "Google rejected the password."),
        ("enter a password", "Google requested a password again."),
        ("use your passkey", "Google offered “Use your passkey.”"),
        ("try another way", "Google offered “Try another way.”"),
        ("2-step verification", "Google displayed 2-Step Verification."),
        ("show password", "Google still showed the password form."),
    ):
        if marker in text:
            return step
    return "No recognized Google step was visible."


def wait_for_passkey_chooser(seat):
    try:
        wait_for(
            lambda: chooser_visible(seat),
            "No in-window passkey chooser appeared.",
            30,
        )
    except RuntimeError as error:
        raise RuntimeError(f"{error} {google_step(page(seat))}") from None


def run(account, directory, socket):
    bridge = directory / "state/enpass-gui/socket"
    bridge.parent.mkdir(parents=True)
    bridge.symlink_to(socket)
    session = directory / "data/browser/session.json"
    env = {"RUST_LOG": "off,browser::passkey_receipt=debug"}
    with Seat(
        [str(ROOT / "target/release/browser")], directory, scale=1, env=env
    ) as seat:
        focus(seat, "browser")
        navigate(seat, START)
        wait_for(
            lambda: "forgot email?" in page(seat),
            "Google did not show the identifier step.",
        )
        require_google(session)
        seat.type(account)
        seat.key("Return")
        wait_for(
            lambda: chooser_visible(seat) or "show password" in page(seat),
            "Google did not offer a recognized sign-in step.",
        )
        if not chooser_visible(seat):
            require_google(session)
            seat.click(*KEY)
            wait_for(
                lambda: "enpass logins" in page(seat),
                "Enpass account picker did not appear.",
            )
            select_account(seat, account)
            print(
                "Password fill requested. Approve the accounts.google.com request in Enpass.",
                flush=True,
            )

            def filled():
                text = page(seat)
                if "did not approve" in text or "could not fill" in text:
                    raise RuntimeError(
                        "Enpass did not approve the Google password fill."
                    )
                return "enpass logins" not in text and "show password" in text

            wait_for(filled, "No Enpass password approval received.", 180)
            require_google(session)
            # The toolbar picker restores focus to the page, not necessarily to
            # the password input. Submit only via Google's visible Next button.
            image = seat.screenshot("current")
            point = seat.find_text(image, "Next")
            if not point:
                raise RuntimeError(
                    f"Google Next button not found. {google_step(seat.text(image))}"
                )
            seat.click(*point)
            wait_for_passkey_chooser(seat)
        choose_enpass(seat, "provider", GOOGLE_ORIGIN)
        print(
            "Passkey requested. Approve the Google passkey sign-in in Enpass.",
            flush=True,
        )
        wait_for(
            lambda: (
                RECEIPT in (directory / "app.log").read_text()
                and reached_settings(session)
            ),
            "Google passkey acceptance was not established.",
            180,
        )
        print(
            "PASS: Enpass returned a Google assertion and Google opened the protected passkey settings page."
        )


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("account")
    account = args.parse_args().account
    socket = (
        Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
        / "enpass-gui/socket"
    )
    if not socket.is_socket():
        raise SystemExit("Open Enpass first.")
    with tempfile.TemporaryDirectory(prefix="google-enpass-seat-") as directory:
        run(account, Path(directory), socket.absolute())
