"""Reopen a tab with the experimental Osso engine, use it, and return to WebKit, in a private seat.

Run from scripts/: python osso_engine_check.py OUT [--binary BROWSER]
`osso-engine` must be beside the Browser binary.
"""

import argparse
from pathlib import Path
from threading import Thread

import seat
from layout import FIRST_TAB_ROW, PAGE_MIDDLE
from session_check import SessionProbe, close_window, profile_env, wait_until
from sidebar_check import require, words
from tab_menu_check import DocumentServer

ROOT = Path(__file__).resolve().parent.parent
OSSO = "Reopen with Osso engine"
WEBKIT = "Reopen with WebKit"
# OCR reads the text of the button only in a row of its own.
POKE_BUTTON = (340, 255)
POKE_TEXT = (206, 225, 600, 60)


class PatientProbe(SessionProbe):
    """Waits long enough for a computer that is busy with other work."""

    def wait(self, name, predicate, timeout=45):
        return super().wait(name, predicate, timeout)


def engines(private):
    """The main processes of the engine: its helpers have other arguments."""
    found = []
    for pid in seat.seat_processes(private.runtime):
        try:
            arguments = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
        except FileNotFoundError:
            continue
        if arguments[0].endswith(b"osso-engine") and arguments[1:2] == [b"embed"]:
            found.append(pid)
    return found


def expect_engines(probe, count):
    wait_until(lambda: len(engines(probe.seat)) == count, f"expected {count} Osso engine processes")


def reopen_first_in_osso(private):
    private.click(*FIRST_TAB_ROW, button="right")
    point = wait_until(lambda: private.find_text(private.screenshot("menu"), "Osso"), "Osso menu")
    private.click(*point)
    wait_until(lambda: engines(private), "Osso process")


def reopen(probe, title, label):
    before = probe.server.count(title)
    probe.context(probe.row(title), first=label)
    probe.choose(label)
    probe.seat.move(*PAGE_MIDDLE)
    probe.expect_load(title, before)
    probe.page(f"{title} document")


def poke(probe):
    probe.seat.click(*POKE_BUTTON)

    def clicked(image):
        text = "".join(word for word, _, _ in words(image, POKE_TEXT, factor=3, psm=7))
        return text if "clicked" in text else None

    probe.wait("clicked", clicked)


def use_osso(probe):
    probe.navigate("Atlas")
    probe.navigate("Atlas")
    probe.session("present")
    reopen(probe, "Atlas", OSSO)
    expect_engines(probe, 1)
    # The cookie of WebKit does not come along.
    probe.session("empty")
    poke(probe)
    probe.navigate("Birch")
    probe.rows("Birch")
    probe.seat.key("Left", ("alt",))
    probe.page("Atlas document")
    probe.seat.key("Right", ("alt",))
    probe.page("Birch document")


def switch_tabs(probe):
    probe.navigate("Cedar", new=True)
    before = probe.server.count("Birch")
    probe.activate("Birch")
    require(probe.server.count("Birch") == before, "the Osso page was loaded again")
    probe.activate("Cedar")
    probe.activate("Birch")


def return_to_webkit_from_page_menu(probe):
    before = probe.server.count("Birch")
    probe.anchor = PAGE_MIDDLE
    probe.seat.click(*PAGE_MIDDLE, button="right")
    probe.choose(WEBKIT)
    probe.expect_load("Birch", before)
    probe.page("Birch document")
    expect_engines(probe, 0)
    probe.session("present")
    poke(probe)
    probe.seat.key("Left", ("alt",))
    probe.page("Atlas document")


def use_page_menu(probe):
    probe.anchor = PAGE_MIDDLE
    probe.seat.click(*PAGE_MIDDLE, button="right")
    before = probe.server.count("Atlas")
    probe.choose(OSSO)
    probe.expect_load("Atlas", before)
    probe.page("Atlas document")
    expect_engines(probe, 1)


def survive_a_crash(probe):
    probe.seat.run("kill", "-9", str(engines(probe.seat)[0]))
    expect_engines(probe, 0)
    before = probe.server.count("Atlas")
    probe.wait("stopped", lambda _: True)
    probe.seat.key("r", ("ctrl",))
    probe.expect_load("Atlas", before)
    probe.page("Atlas document")
    expect_engines(probe, 1)


def move_to_a_new_window(probe):
    before = probe.server.count("Atlas")
    probe.seat.drag(probe.row("Atlas"), PAGE_MIDDLE, steps=40)
    wait_until(lambda: len(probe.seat.window_ids("browser")) == 2, "no second window", timeout=45)
    probe.rows("Atlas")
    probe.page("Atlas document")
    probe.seat.run("niri", "msg", "action", "set-column-width", "70%")
    poke(probe)
    require(probe.server.count("Atlas") == before, "the move loaded the page again")
    expect_engines(probe, 1)
    # Closing the window ends the engine of its tab.
    probe.seat.run("niri", "msg", "action", "close-window")
    expect_engines(probe, 0)
    probe.page("Cedar document")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=seat.executable_path, default=ROOT / "target/debug/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    server = DocumentServer()
    Thread(target=server.serve_forever, daemon=True).start()
    env = dict(profile_env(args.out / "profile"), RUST_LOG="browser=debug,warn")
    with seat.Seat([str(args.binary)], args.out, scale=1, env=env, renderer=args.renderer) as private:
        private.wait_for_window("browser", timeout=45)
        probe = PatientProbe(private, server)
        for step in (
            use_osso,
            switch_tabs,
            return_to_webkit_from_page_menu,
            use_page_menu,
            survive_a_crash,
            move_to_a_new_window,
        ):
            step(probe)
            print("ok", step.__name__, flush=True)
        close_window(private)


if __name__ == "__main__":
    main()
