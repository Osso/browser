"""Exercise private-window isolation and menu actions in the headless seat."""

import argparse
from pathlib import Path
from threading import Thread

from PIL import Image

import seat
from bookmarks_check import bookmark_popup, popup_text
from layout import (BOOKMARK_ROWS, BOOKMARKS_WITH_TOP_HISTORY, DOCUMENT_SESSION_CROP, HISTORY_ROWS,
                    RECENT_ROWS, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF, bookmark_menu_item)
from recent_check import open_recent
from sidebar_check import require
from tab_menu_check import CTRL, CONTAINER_PROFILE, DocumentServer
from windows_check import (PREFS, browser_windows, close, dimensions, expect_exit,
                           find_text, focus, run_seat, wait_for)
from session_store import read_session

PRIVATE = "Private window — "
CTRL_SHIFT = ("ctrl", "shift")


class PrivateIconServer(DocumentServer):
    def load_document(self, title, session):
        body = super().load_document(title, session)
        if title == "Cedar":
            return body.replace(b"/sidebar-maple.png", b"/favicon.png")
        return body


def cached_icons(profile):
    return set((profile / "data/browser/session-icons").glob("*.png"))


def has_cedar_icon(profile):
    for path in cached_icons(profile):
        with Image.open(path) as icon:
            red, green, blue = icon.convert("RGB").getpixel((0, 0))
            if red > 200 and green < 50 and blue < 50:
                return True
    return None


def window_id(probe, page, private=False):
    def match():
        windows = browser_windows(probe.seat)
        return next((w["id"] for w in windows if w["title"]
                     and w["title"].startswith(PRIVATE) == private and page in w["title"]), None)
    return wait_for(f"no {'private' if private else 'normal'} window for {page}", match)


def wait_closed(probe, identifier):
    wait_for(f"window {identifier} was not closed", lambda: True if not any(
        w["id"] == identifier for w in browser_windows(probe.seat)) else None)


def visible_text(probe, label, area):
    return probe.wait(label.lower().replace(" ", "-"), lambda image: find_text(image, label, area))


def check_cookie(probe, value):
    x, y, w, h = DOCUMENT_SESSION_CROP
    visible_text(probe, f"Session {value}", (x, y, w, 2 * h))


def check_isolation(probe, profile):
    probe.navigate("Birch")
    normal = window_id(probe, "Birch")
    probe.session("empty")
    normal_icons = wait_for("normal Birch favicon was not cached", lambda: cached_icons(profile) or None)
    require(not has_cedar_icon(profile), "Cedar favicon was already cached before the private visit")
    probe.seat.key("p", CTRL_SHIFT)
    private = window_id(probe, "New Tab", private=True)
    visible_text(probe, "Private browsing", (170, 0, 500, 105))
    probe.navigate("Atlas")
    probe.navigate("Cedar", new=True)
    check_cookie(probe, "present")
    require(cached_icons(profile) == normal_icons, "private Cedar favicon reached the cache")
    probe.seat.click(*probe.row("Cedar"), button="middle")
    open_recent(probe.seat)
    visible_text(probe, "No closed tabs", dimensions(RECENT_ROWS))
    focus(probe.seat, normal)
    probe.navigate("Birch")
    probe.session("empty")
    probe.seat.click(*TOP_HISTORY_BUTTON)
    visible_text(probe, "Birch", dimensions(HISTORY_ROWS))
    history = profile / "data/browser/history.jsonl"
    contents = history.read_text()
    require(probe.server.url("Birch") in contents, "normal control visit was not persisted")
    for title in ("Atlas", "Cedar"):
        url = probe.server.url(title)
        require(url not in contents, f"private {title} visit reached history")
        require(url not in probe.engine_log(), f"private {title} address reached the debug log")
    session = profile / "data/browser/session.json"
    saved = read_session(session)["windows"]
    require(len(saved) == 1, f"saved {len(saved)} windows while private was open")
    require([tab["url"] for tab in saved[0]["tabs"]] == [probe.server.url("Birch")],
            "the profile snapshot did not contain exactly the normal tab")
    close(probe.seat, private)
    wait_closed(probe, private)
    require(cached_icons(profile) == normal_icons, "closing the private window cached the Cedar favicon")
    focus(probe.seat, normal)
    probe.seat.key("p", CTRL_SHIFT)
    fresh = window_id(probe, "New Tab", private=True)
    probe.navigate("Delta")
    check_cookie(probe, "empty")
    close(probe.seat, fresh)
    wait_closed(probe, fresh)
    focus(probe.seat, normal)
    probe.seat.click(*TOP_HISTORY_BUTTON)
    return normal


def reopen(probe, title, target):
    probe.context(probe.row(title))
    probe.submenu("Reopen in")
    probe.seat.click(*probe.menu_item(target, depth=1))


def navigate_unassigned(probe, title, new=False):
    # The isolation fixture assigns 127.0.0.1 to Work. Reopen in is disabled
    # for a forced container; the same loopback server also accepts localhost.
    if new:
        probe.seat.key("t", CTRL)
    probe.navigate_url(probe.server.url(title).replace("127.0.0.1", "localhost"))
    probe.page(f"{title} document")


def check_reopen(probe, normal, profile):
    probe.navigate("Cedar", new=True)
    wait_for("normal Cedar favicon was not cached", lambda: has_cedar_icon(profile))
    navigate_unassigned(probe, "Cedar")
    reopen(probe, "Cedar", "New private window")
    private = window_id(probe, "Cedar", private=True)
    focus(probe.seat, normal)
    probe.rows("Birch")
    navigate_unassigned(probe, "Amber", new=True)
    reopen(probe, "Amber", "Reopen in private window")
    require(window_id(probe, "Amber", private=True) == private, "existing private window was not reused")
    focus(probe.seat, normal)
    probe.rows("Birch")
    focus(probe.seat, private)
    reopen(probe, "Amber", "Reopen in normal window")
    require(window_id(probe, "Amber") == normal, "existing normal window was not reused")
    focus(probe.seat, private)
    probe.rows("Cedar")
    reopen(probe, "Cedar", "New normal window")
    reopened = window_id(probe, "Cedar")
    require(reopened != normal, "new normal window did not open")
    wait_closed(probe, private)
    close(probe.seat, reopened)
    wait_closed(probe, reopened)


def check_bookmark(probe, normal):
    focus(probe.seat, normal)
    probe.navigate("Birch")
    probe.seat.key("d", CTRL)
    probe.seat.click(*BOOKMARKS_WITH_TOP_HISTORY)
    visible_text(probe, "Other Bookmarks", dimensions(BOOKMARK_ROWS))
    anchor = visible_text(probe, "Birch", dimensions(BOOKMARK_ROWS))
    probe.seat.click(*anchor, button="right")
    bounds = bookmark_popup(anchor)
    root = popup_text(bounds, "open in")
    probe.wait("bookmark-open-in", lambda image: root(image)[0] or None)
    probe.seat.click(*bookmark_menu_item(bounds, 0))
    destination = popup_text(bounds, "open in private window")
    probe.wait("bookmark-open-in-private-window", lambda image: destination(image)[0] or None)
    probe.seat.click(*visible_text(probe, "private", dimensions(bounds)))
    private = window_id(probe, "Birch", private=True)
    focus(probe.seat, private)
    probe.page("Birch document")
    check_cookie(probe, "empty")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out.resolve()
    target = seat.TARGET.resolve() / "debug"
    config = out / "config/browser"
    config.mkdir(parents=True, exist_ok=True)
    (config / "prefs.toml").write_text(PREFS + TOP_HISTORY_PREF)
    (config / "containers.toml").write_text(CONTAINER_PROFILE + 'sites = ["127.0.0.1"]\n')

    def checks(probe):
        normal = check_isolation(probe, out)
        check_reopen(probe, normal, out)
        check_bookmark(probe, normal)
        probe.seat.key("q", CTRL_SHIFT)
        expect_exit(probe)

    with PrivateIconServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            run_seat(target / "browser", out, server, out, checks)
        finally:
            server.shutdown()
    print("PASS: private cookies, history, closed tabs, session files, and menu actions")


if __name__ == "__main__":
    main()
