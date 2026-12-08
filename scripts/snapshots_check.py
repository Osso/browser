"""Exercise saved snapshots in a private cage + nested niri seat.

From scripts/: python snapshots_check.py OUT (build debug binaries and examples first).
"""

import argparse
from datetime import datetime, timezone
import json
import tomllib
from pathlib import Path
from threading import Thread

import seat
from layout import (
    FIRST_PINNED_TILE,
    MARGIN,
    NOTICE_REGION,
    SCREEN_HEIGHT,
    SCREEN_WIDTH,
    SIDEBAR_WIDTH,
    STYLE,
)
from private_windows_check import CTRL_SHIFT, window_id
from session_check import SessionProbe, create_tree, profile_env, session_path
from sidebar_check import require
from tab_menu_check import (
    CONTAINER_PROFILE,
    CTRL,
    TITLES,
    DocumentServer,
    text_positions,
)
from windows_check import browser_windows, expect_exit, focus, wait_for

SHORTCUT = ("ctrl", "alt")
AUTO_CAPTURE_EARLIEST_SECONDS = 115
# create_tree (session_check.py) uses Set color, which the default tab menu omits.
PREFS = '''"session.restore" = false
"menu.tab_layout" = '["reopen","pin","duplicate","edit_title","color"]'
"shortcuts.create_snapshot" = "ctrl-alt-j"
"shortcuts.open_snap_viewer" = "ctrl-alt-k"
'''
FULL_SCREEN = (0, 0, SCREEN_WIDTH, SCREEN_HEIGHT)
VIEW_HEADER = (0, 0, SCREEN_WIDTH, 122)
SESSION_SENTINEL = b'{"windows": []}\n'


def saved_files(profile):
    return sorted((profile / "data/browser/snapshots").glob("snapshot-*.json"))


def expect_count(profile, count):
    def matches():
        paths = saved_files(profile)
        return paths if len(paths) == count else None

    return wait_for(f"Expected {count} snapshots", matches)


def read(path):
    return json.loads(path.read_text())


def ui_point(probe, label, box=FULL_SCREEN):
    def locate(image):
        return next(iter(text_positions(image, label, box)), None)

    name = label.lower().replace(" ", "-").replace("/", "-")
    return probe.wait(name, locate)


def click_label(probe, label, box=FULL_SCREEN):
    probe.seat.click(*ui_point(probe, label, box))


def open_viewer(probe):
    probe.seat.key("k", SHORTCUT)
    ui_point(probe, "Create snapshot", VIEW_HEADER)


def start_profile(profile):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(PREFS)
    (config / "containers.toml").write_text(CONTAINER_PROFILE)
    (profile / "config/user-dirs.dirs").write_text(f'XDG_DOWNLOAD_DIR="{profile / "downloads"}"\n')
    session = session_path(profile)
    session.parent.mkdir(parents=True)
    session.write_bytes(SESSION_SENTINEL)
    return config


def inspect_saved(path, server):
    saved = read(path)
    require(not saved["automatic"], "Manual capture was recorded as automatic")
    require(len(saved["windows"]) == 2, "Capture must include two normal windows and no private window")
    tabs = {tab["url"]: tab for window in saved["windows"] for tab in window["tabs"]}
    require(server.url("Amber") not in tabs, "Private Amber tab leaked into snapshot")
    root, child = (tabs[server.url(page)] for page in ("Atlas", "Delta"))
    require(root["folded"] and child["parent"] == root["id"], "Capture did not retain the folded tree")
    require(child["custom_title"] == "Grove" and child["container"] == "work", "Capture lost the title or container")
    require(tabs[server.url("Cedar")]["pinned"], "Capture lost the Cedar pin")
    require(tabs[server.url("Spruce")]["panel"] == "tabs", "Capture lost the second window's tab")
    require(any(panel["name"] == "Tabs" for panel in saved["panels"]), "Capture lost the panel definition")
    require(any(container["name"] == "Work" for container in saved["containers"]), "Capture lost the container definition")
    return saved


def portable(saved):
    require(bool(saved.get("capture_profile")), "Local capture lacks profile provenance")
    return {key: value for key, value in saved.items() if key != "capture_profile"}


def export_import_remove(probe, profile, export, expected):
    # The file field is between the create and import actions in the viewer header.
    click_label(probe, "/path/to/snapshot.json", VIEW_HEADER)
    probe.seat.type(str(export))
    click_label(probe, "Export JSON")
    wait_for("Export file did not appear", lambda: export.exists() or None)
    require(read(export) == portable(expected), "Export did not contain the portable snapshot")
    click_label(probe, "Import JSON", VIEW_HEADER)
    expect_count(profile, 3)
    click_label(probe, "Remove snapshot")
    click_label(probe, "Confirm removal")
    expect_count(profile, 2)
    ui_point(probe, "Snapshot removed")
    require(export.exists(), "Removing an imported snapshot deleted its export")


def import_sidebery_snapshot(probe, profile, path, server):
    path.write_text(json.dumps({
        "id": "m3import", "time": 1770000000000, "containers": {},
        "sidebar": {"nav": ["reading"], "panels": {"reading": {
            "type": 2, "id": "reading", "name": "Reading", "color": "blue",
        }}},
        "tabs": [[[{"url": server.url("Cedar"), "title": "Imported Note", "panelId": "reading"}]]],
    }))
    click_label(probe, "/path/to/snapshot.json", VIEW_HEADER)
    probe.seat.type(str(path))
    click_label(probe, "Import JSON", VIEW_HEADER)
    imported = expect_count(profile, 3)[-1]
    require(read(imported)["windows"][0]["tabs"][0]["url"] == server.url("Cedar"), "Wrong Sidebery URL")
    ui_point(probe, "Imported Note", (SIDEBAR_WIDTH, 0, SCREEN_WIDTH - SIDEBAR_WIDTH, SCREEN_HEIGHT))
    click_label(probe, "Remove snapshot")
    click_label(probe, "Confirm removal")
    expect_count(profile, 2)


def snapshot_seat(profile, out):
    env = {**profile_env(profile), "HOME": str(profile)}
    return seat.Seat([str(seat.TARGET / "debug/browser")], out, env=env, scale=1)


def capture_before_restart(profile, out, server):
    with snapshot_seat(profile, out) as private:
        private.wait_for_window("browser")
        probe = SessionProbe(private, server)
        create_tree(probe)
        probe.activate("Atlas")
        private.key("n", CTRL)
        focus(private, window_id(probe, "New Tab"))
        probe.navigate("Spruce")
        normal = window_id(probe, "Spruce")
        private.key("p", CTRL_SHIFT)
        focus(private, window_id(probe, "New Tab", private=True))
        probe.navigate("Amber")
        window_id(probe, "Amber", private=True)
        private.key("j", SHORTCUT)
        first, = expect_count(profile, 1)
        inspect_saved(first, server)
        focus(private, normal)
        ui_point(probe, "Snapshot saved", NOTICE_REGION)
        open_viewer(probe)
        click_label(probe, "Create snapshot", VIEW_HEADER)
        _, current = expect_count(profile, 2)
        expected = inspect_saved(current, server)
        require(not (profile / "downloads").exists(), "Default settings exported a capture")
        export_import_remove(probe, profile, out / "export.json", expected)
        focus(private, normal)
        private.key("q", CTRL_SHIFT)
        expect_exit(probe)
    return expected


def restored_tree(probe):
    probe.context(FIRST_PINNED_TILE)
    probe.menu_item("Unpin")
    probe.seat.key("Escape")
    probe.rows("Atlas")
    x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAV_MARGIN"] + STYLE["FAVICON"] // 2
    _, y = probe.row("Atlas")
    probe.seat.click(x, y)
    root, child = probe.rows("Atlas", "Grove")
    require(child[1] > root[1] + 6, "Restored Grove row was not a child of Atlas")
    probe.seat.click(*probe.row("Grove"))
    probe.page("Delta document")
    require(probe.server.count("Delta") >= 2, "Restored child URL did not navigate")


def restore_after_restart(profile, out, server, saved):
    started = datetime.now(timezone.utc)
    with snapshot_seat(profile, out) as private:
        private.wait_for_window("browser")
        probe = SessionProbe(private, server)
        window_id(probe, "New Tab")
        require(len(browser_windows(private)) == 1, "Startup restored the snapshot without the viewer")
        open_viewer(probe)
        import_sidebery_snapshot(probe, profile, out / "sidebery.json", server)
        check_folds(probe)
        click_label(probe, "Open all windows")
        window_id(probe, "Spruce")
        with_tree = next(window for window in saved["windows"] if len(window["tabs"]) > 1)
        first = with_tree["tabs"][0]
        require(first["id"] != with_tree["active_tab"], "Test needs a different saved active tab")
        restored = window_id(probe, first["title"])
        focus(private, restored)
        restored_tree(probe)
        config = profile / "config/browser/containers.toml"
        entries = tomllib.loads(config.read_text())["container"]
        require([entry["name"] for entry in entries] == ["Work"], "Restore did not recreate Work")
        private.key("p", CTRL_SHIFT)
        focus(private, window_id(probe, "New Tab", private=True))
        probe.navigate("Amber")
        automatic_snapshot_and_prune(profile, server, started)
        focus(private, restored)
        check_selected_private_restore(probe)
        focus(private, restored)
        private.key("q", CTRL_SHIFT)
        expect_exit(probe)


def check_folds(probe):
    area = (SIDEBAR_WIDTH, 0, SCREEN_WIDTH - SIDEBAR_WIDTH, SCREEN_HEIGHT)
    click_label(probe, "Expand branch", area)
    for section in ("panel", "window"):
        _, child_y = ui_point(probe, "Grove", area)
        above_child = (SIDEBAR_WIDTH, 0, SCREEN_WIDTH - SIDEBAR_WIDTH, child_y)
        collapse = f"Collapse {section}"
        controls = text_positions(probe.seat.screenshot(collapse), collapse, above_child)
        require(bool(controls), f"No {section} collapse control above saved child")
        probe.seat.click(*max(controls, key=lambda point: point[1]))
        expand = f"Expand {section}"
        ui_point(probe, expand, area)
        require(not text_positions(probe.seat.screenshot(expand), "Grove", area), "Collapsed child still visible")
        click_label(probe, expand, area)
        ui_point(probe, "Grove", area)


def check_selected_private_restore(probe):
    open_viewer(probe)
    area = (SIDEBAR_WIDTH, 0, SCREEN_WIDTH - SIDEBAR_WIDTH, SCREEN_HEIGHT)
    # The automatic capture can be a new snapshot, with Atlas still saved folded.
    if text_positions(probe.seat.screenshot("branch-state"), "Expand branch", area):
        click_label(probe, "Expand branch", area)
    _, y = ui_point(probe, "Grove", area)
    selector = (SIDEBAR_WIDTH, y - 10, 160, 28)
    click_label(probe, "Select", selector)
    ui_point(probe, "Selected", selector)
    load_count = probe.server.count("Delta")
    footer = (SIDEBAR_WIDTH, SCREEN_HEIGHT - 60, SCREEN_WIDTH - SIDEBAR_WIDTH, 60)
    click_label(probe, "Open in private window", footer)
    probe.expect_load("Delta", load_count)
    probe.page("Delta document")
    focused = json.loads(probe.seat.run("niri", "msg", "--json", "focused-window"))
    require(focused["title"].startswith("Private window — "), "Selected tab did not open in a private window")


def automatic_snapshot_and_prune(profile, server, started):
    def retained():
        files = saved_files(profile)
        return read(files[0]) if len(files) == 1 and read(files[0])["automatic"] else None

    saved = wait_for("One automatic snapshot did not replace older snapshots", retained, timeout=150)
    elapsed = datetime.fromisoformat(saved["created"]) - started
    require(elapsed.total_seconds() >= AUTO_CAPTURE_EARLIEST_SECONDS,
            f"First automatic capture did not wait through startup and one full interval: {elapsed}")
    urls = [tab["url"] for window in saved["windows"] for tab in window["tabs"]]
    require(server.url("Delta") in urls and server.url("Spruce") in urls, "Automatic capture lost normal tabs")
    require(server.url("Amber") not in urls, "Automatic capture included a private tab")
    downloads = profile / "downloads/Sidebery"
    exports = wait_for("Automatic export did not appear", lambda: list(downloads.glob("snapshot-*.json")) or None)
    require(len(exports) == 1 and read(exports[0]) == portable(saved),
            "Automatic export did not preserve the portable snapshot")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out.resolve()
    profile = out / "profile"
    config = start_profile(profile)
    original_mtime = session_path(profile).stat().st_mtime_ns
    TITLES.add("Spruce")
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            saved = capture_before_restart(profile, out / "capture", server)
            (config / "containers.toml").unlink()
            (config / "prefs.toml").write_text(PREFS + '"snapshots.interval" = 1\n"snapshots.limit" = 1\n"snapshots.auto_export" = true\n')
            restore_after_restart(profile, out / "restart", server, saved)
        finally:
            server.shutdown()
    require(session_path(profile).read_bytes() == SESSION_SENTINEL, "Snapshots overwrote the startup session")
    require(session_path(profile).stat().st_mtime_ns == original_mtime, "Snapshots touched the startup session")
    print("PASS: manual and shortcut capture, private exclusion, export/import/removal, restart and selected private restore, automatic retention and export")


if __name__ == "__main__":
    main()
