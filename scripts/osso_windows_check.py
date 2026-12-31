"""Open windows from a page in the Osso engine, use their dialogs and the clipboard, in a private seat.

Run from scripts/: python osso_windows_check.py OUT [--binary BROWSER]
`osso-engine` must be beside the Browser binary.
"""

import argparse
from pathlib import Path
from threading import Thread

import seat
from layout import PAGE_MIDDLE
from osso_engine_check import OSSO, ROOT, PatientProbe, expect_engines
from session_check import close_window, profile_env
from sidebar_check import words
from tab_menu_check import DocumentServer

# In fixtures/osso-window.html.
LINK = (340, 190)
ASK = (388, 260)
FIELD = (388, 324)
CLOSE = (388, 387)
DIALOG = (430, 280, 420, 75)


def open_window(probe):
    probe.seat.click(*LINK)
    probe.rows("Delta", "Amber")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Amber document")
    expect_engines(probe, 1)


def give_each_window_a_tab(probe):
    probe.navigate_url(f"http://127.0.0.1:{probe.server.server_port}/osso-window.html?Delta")
    probe.rows("Delta")
    probe.context(probe.row("Delta"), first=OSSO)
    probe.choose(OSSO)
    expect_engines(probe, 1)
    probe.page("Delta document")
    open_window(probe)
    probe.activate("Delta")
    probe.activate("Amber")


def answer_a_dialog(probe):
    probe.seat.click(*ASK)

    def question(image):
        text = " ".join(word for word, _, _ in words(image, DIALOG, factor=3, psm=6))
        return text if "document" in text else None

    probe.wait("dialog", question)
    probe.seat.type("Cedar")
    probe.seat.key("Return")
    probe.page("Cedar document")


def use_the_clipboard(probe):
    probe.seat.click(*FIELD)
    probe.seat.type("Birch")
    probe.page("Birch document")
    probe.seat.key("a", ("ctrl",))
    probe.seat.key("c", ("ctrl",))
    probe.seat.key("Delete")
    probe.page("Empty document")
    probe.seat.key("v", ("ctrl",))
    probe.page("Birch document")


def close_windows(probe):
    # The page closes its window.
    probe.seat.click(*CLOSE)
    probe.rows("Delta")
    probe.page("Delta document")
    # The user closes it.
    open_window(probe)
    probe.seat.key("w", ("ctrl",))
    probe.rows("Delta")
    probe.page("Delta document")


def outlive_the_first_window(probe):
    open_window(probe)
    probe.activate("Delta")
    probe.seat.key("w", ("ctrl",))
    probe.rows("Amber")
    probe.page("Amber document")
    probe.seat.key("r", ("ctrl",))
    probe.page("Amber document")
    probe.seat.key("t", ("ctrl",))
    probe.seat.click(*probe.row("Amber"), button="middle")
    expect_engines(probe, 0)


def move_background_child(probe):
    from windows_check import WINDOW_PICKER_REGION, find_text, focus, window_menu_entry

    private = probe.seat
    probe.activate("Delta")
    original, = private.window_ids("browser")
    private.key("n", ("ctrl",))
    private.wait_for_window("browser", timeout=45)
    from session_check import wait_until

    wait_until(lambda: len(private.window_ids("browser")) == 2, "no destination")
    probe.navigate("Birch")
    focus(private, original)
    probe.page("Delta document")
    probe.context(probe.row("Amber"))
    probe.submenu("Move to")
    private.click(*window_menu_entry(probe))
    probe.wait("destination", lambda image: find_text(image, "Birch", WINDOW_PICKER_REGION))
    private.key("Down")
    private.key("Return")
    focus(private, original)
    probe.rows("Delta")
    probe.page("Delta document")
    private.click(*FIELD)
    private.type("Cedar")
    probe.page("Cedar document")
    other, = set(private.window_ids("browser")) - {original}
    focus(private, other)
    probe.page("Birch document")
    probe.activate("Amber")
    expect_engines(probe, 1)
    private.key("q", ("ctrl", "shift"))
    private.wait_for_app_exit()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=seat.executable_path, default=ROOT / "target/debug/browser")
    parser.add_argument("--move", action="store_true", help="move a background child to another window")
    args = parser.parse_args()
    server = DocumentServer()
    Thread(target=server.serve_forever, daemon=True).start()
    env = dict(profile_env(args.out / "profile"), RUST_LOG="browser=debug,warn")
    with seat.Seat([str(args.binary)], args.out, scale=1, env=env) as private:
        private.wait_for_window("browser", timeout=45)
        probe = PatientProbe(private, server)
        if args.move:
            give_each_window_a_tab(probe)
            move_background_child(probe)
            print("ok move_background_child")
            return
        for step in (give_each_window_a_tab, answer_a_dialog, use_the_clipboard, close_windows,
                     outlive_the_first_window):
            step(probe)
            print("ok", step.__name__, flush=True)
        close_window(private)


if __name__ == "__main__":
    main()
