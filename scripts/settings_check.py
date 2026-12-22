"""Check the settings pages: recorded shortcuts, refused keys and the live interface size.

Run: python scripts/settings_check.py OUT_DIR [--binary PATH] [--renderer pixman]

OUT_DIR must be empty. It shows only Browser's own pages, so any seat can run it.
"""

import argparse
import time
import tomllib
from pathlib import Path

from config_check import region_text
from layout import (ADDRESS_CLICK, ADDRESS_REGION, CONFIG_LEFT, CONFIG_PAGES, CONFIG_RIGHT, PAGE_Y,
                    SHORTCUT_FIRST_KEY, SHORTCUT_ROWS, SHORTCUT_SEARCH, config_page_button, seat_px)
from seat import Seat, TARGET
from tab_menu_check import text_positions

APPEARANCE, SHORTCUTS = 1, 2
# Written by hand: a key taken from "Next panel", and one key for two actions.
PREFS = """"shortcuts.fold_branch" = "Alt+Period"
"shortcuts.pin_tabs" = "alt-shift-k"
"shortcuts.unload_tabs" = "alt-shift-k"
"""
LARGER = (CONFIG_RIGHT - seat_px(33), PAGE_Y + seat_px(169))


def wait(label, read, expected, timeout=8):
    deadline = time.monotonic() + timeout
    while True:
        actual = read()
        if expected(actual):
            print(f"PASS {label}", flush=True)
            return actual
        if time.monotonic() >= deadline:
            raise AssertionError(f"{label}: {actual!r}")
        time.sleep(0.25)


def saved(seat):
    # The desktop and Agent builds use different profile directories.
    files = (seat.out / "config").glob("browser*/prefs.toml")
    return tomllib.loads(max(files, key=lambda path: path.stat().st_mtime_ns).read_text())


def text(seat, name, box=SHORTCUT_ROWS):
    return " ".join(region_text(seat.screenshot(name), box).split())


def visit(seat, address):
    # The check gives Ctrl+L's action another key.
    seat.click(*ADDRESS_CLICK)
    seat.key("a", ("ctrl",))
    seat.type(address)
    seat.key("Return")


def open_settings(seat):
    visit(seat, "about:config")
    wait("about:config opens", lambda: text_positions(seat.screenshot("settings"), "Appearance", CONFIG_PAGES), bool)


def open_shortcuts(seat, query, search=SHORTCUT_SEARCH):
    seat.click(*config_page_button(SHORTCUTS))
    wait("the Shortcuts page opens", lambda: text(seat, "shortcuts"), lambda page: "click a key to change it" in page)
    seat.click(*search)
    seat.key("a", ("ctrl",))
    seat.type(query)
    wait(f"finds {query}", lambda: text(seat, "found"), lambda found: query in found)


def record(seat, key, mods):
    seat.click(*SHORTCUT_FIRST_KEY)
    time.sleep(0.3)
    seat.key(key, mods)
    time.sleep(0.3)


def address_accepts(seat, key, mods):
    """Whether the key puts typed text in the address field."""
    seat.click(*SHORTCUT_SEARCH)
    seat.key(key, mods)
    seat.type("zebra")
    time.sleep(0.5)
    reached = "zebra" in text(seat, "address", ADDRESS_REGION)
    seat.key("Escape")
    return reached


def check_saved_file(seat):
    seat.click(*config_page_button(SHORTCUTS))
    # The notice above moves the search field down.
    search = wait("the search field is found", lambda: text_positions(
        seat.screenshot("notice"), "Search shortcuts", (CONFIG_LEFT, PAGE_Y, CONFIG_RIGHT - CONFIG_LEFT, 250)), bool)
    open_shortcuts(seat, "fold the branch", search[0])
    page = text(seat, "hand-written")
    assert "alt+." in page.replace(" ", ""), page
    assert "not used" in page and "alt-shift-k" in page, page
    print("PASS a key written by hand is in use, and a double key is named", flush=True)


def check_recording(seat):
    open_shortcuts(seat, "go to the address bar")
    record(seat, "a", ())
    wait("a typing key is refused", lambda: text(seat, "refused"), lambda page: "web pages need" in page)
    assert "shortcuts.focus_address" not in saved(seat)
    record(seat, "y", ("alt", "shift"))
    wait("a recorded key is saved", lambda: saved(seat).get("shortcuts.focus_address"), lambda key: key == "alt-shift-y")
    assert address_accepts(seat, "y", ("alt", "shift")), "the recorded key does nothing"
    print("PASS the recorded key works at once", flush=True)
    assert not address_accepts(seat, "l", ("ctrl",)), "the replaced key still works"
    print("PASS the replaced key does nothing", flush=True)


def check_question(seat):
    open_shortcuts(seat, "go to the address bar")
    record(seat, "t", ("ctrl",))
    wait("a key in use is asked about", lambda: text(seat, "question"), lambda page: "new tab" in page)
    seat.key("Escape")
    time.sleep(0.4)
    assert saved(seat)["shortcuts.focus_address"] == "alt-shift-y", saved(seat)
    page = text(seat, "question-canceled")
    assert "go to the address bar" in page and "new tab" not in page, page
    print("PASS Escape keeps both actions' keys", flush=True)


def check_leaving(seat):
    open_shortcuts(seat, "go to the address bar")
    seat.click(*SHORTCUT_FIRST_KEY)
    visit(seat, "about:certificates")
    wait("another page opens", lambda: text(seat, "certificates"), lambda page: "ca roots" in page)
    open_settings(seat)
    assert saved(seat)["shortcuts.focus_address"] == "alt-shift-y", saved(seat)
    print("PASS leaving the page ends the recording", flush=True)


def last_page_position(seat, name):
    (position,) = text_positions(seat.screenshot(name), "Certificates", CONFIG_PAGES)
    return position


def check_interface_size(seat):
    seat.click(*config_page_button(APPEARANCE))
    wait("the Appearance page opens", lambda: text(seat, "appearance"), lambda page: "interface size" in page)
    before = last_page_position(seat, "normal-size")
    seat.click(*LARGER)
    wait("the interface size is saved", lambda: saved(seat).get("appearance.interface_size"), lambda size: size == 105)
    wait("the page list grows at once", lambda: last_page_position(seat, "larger"),
         lambda position: position[1] > before[1] + 5)
    seat.key("Escape")
    wait("Escape goes back to Preferences", lambda: text(seat, "back"), lambda page: "preference name" in page)


def launch(args, out, prefs, checks):
    for profile in ("browser", "browser-agent"):
        (out / "config" / profile).mkdir(parents=True)
        (out / "config" / profile / "prefs.toml").write_text(prefs)
    with Seat([str(args.binary.resolve())], out, renderer=args.renderer) as seat:
        time.sleep(4)
        open_settings(seat)
        for check in checks:
            check(seat)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    out = args.out.resolve()
    launch(args, out / "hand-written", PREFS, [check_saved_file])
    launch(args, out / "edited", "", [check_recording, check_question, check_leaving, check_interface_size])


if __name__ == "__main__":
    main()
