"""Verify snapshot container identity with synthetic jars on a private Wayland seat.

From scripts/: python snapshot_identity_check.py OUT (build browser and vpointer first).
"""

import argparse
import json
import tomllib
from pathlib import Path
from uuid import uuid4

from containers_check import ContainersCheck, fixture_server
from private_windows_check import CTRL_SHIFT, wait_closed, window_id
from session_check import session_path
from sidebar_check import require
from snapshots_check import SHORTCUT, VIEW_HEADER, FULL_SCREEN, expect_count, read, snapshot_seat
from tab_menu_check import text_positions
from windows_check import browser_windows, close, focus, wait_for

PREFS = '''"session.restore" = {}
"shortcuts.create_snapshot" = "ctrl-alt-j"
"shortcuts.open_snap_viewer" = "ctrl-alt-k"
'''
CONFIG = '''[[container]]
id = "alpha"
name = "Twin"
color = "orange"
icon = "fingerprint"
sites = ["localhost"]

[[container]]
id = "beta"
name = "Twin"
color = "orange"
icon = "fingerprint"
'''
TABS = (("Atlas", "alpha", "ALPHA"), ("Cedar", "beta", "BETA"), ("Amber", None, "SHARED"))


def ui_point(check, label, box=FULL_SCREEN):
    name = label.lower().replace(" ", "-").replace("/", "-")
    _, point = check.wait(name, lambda image: next(iter(text_positions(image, label, box)), None))
    return point


def click_label(check, label, box=FULL_SCREEN):
    check.seat.click(*ui_point(check, label, box))


def open_viewer(check):
    check.seat.key("k", SHORTCUT)
    ui_point(check, "Create snapshot", VIEW_HEADER)


def seed_profile(profile, requests):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(PREFS.format("true"))
    (config / "containers.toml").write_text(CONFIG)
    session = session_path(profile)
    session.parent.mkdir(parents=True)
    windows = []
    for title, container, _ in TABS:
        tab = {"id": 1, "panel": "tabs", "title": title,
               "url": requests.probe(title), "container": container}
        windows.append({"active_panel": "tabs", "active_tab": 1,
                        "panels": [{"id": "tabs", "active_tab": 1}], "tabs": [tab]})
    session.write_text(json.dumps({"windows": windows}))
    return config


def stop(check):
    check.seat.key("q", CTRL_SHIFT)
    check.seat.wait_for_app_exit()


def capture(profile, out, requests):
    with snapshot_seat(profile, out) as private:
        private.wait_for_window("browser")
        check = ContainersCheck(private, requests, profile)
        for title, _, value in TABS:
            focus(private, window_id(check, title))
            check.go(title, value, set=value)
            check.go(title, value, tag=title)
        private.key("j", SHORTCUT)
        saved, = expect_count(profile, 1)
        captured = {win["tabs"][0]["title"]: win["tabs"][0] for win in read(saved)["windows"]}
        for title, container, _ in TABS:
            require(captured[title].get("container") == container, f"{title}: wrong captured identity")
            require("set=" not in captured[title]["url"], f"{title}: capture must not write on restore")
        stop(check)
    return saved


def storage_roots(profile):
    return [profile / f"{root}/browser/containers" for root in ("data", "cache")]


def container_ids(config):
    return {entry["id"] for entry in tomllib.loads(config.read_text())["container"]}


def remove_current(check, profile, count):
    click_label(check, "Remove snapshot")
    click_label(check, "Confirm removal")
    expect_count(profile, count)


def open_and_check(check, requests, values, viewer, case):
    before = len(requests.entries)
    click_label(check, "Open all windows")
    restored = {title: window_id(check, title) for title in values}
    for title, value in values.items():
        identifier = restored[title]
        focus(check.seat, identifier)
        check.storage(value)
        loaded = [entry for entry in requests.entries[before:] if entry["tag"] == title]
        cookie = None if value == "EMPTY" else f"identity={value}"
        require(len(loaded) == 1 and loaded[0]["cookie"] == cookie,
                f"{case} {title}: expected one request with {cookie!r}, got {loaded!r}")
        close(check.seat, identifier)
        wait_closed(check, identifier)
    focus(check.seat, viewer)
    ui_point(check, "Open all windows")
    print(f"PASS {case}: {values} (document cookie, localStorage, and HTTP request cookies)", flush=True)


def import_from(check, path):
    field = ui_point(check, "/path/to/snapshot.json", VIEW_HEADER)
    check.seat.click(*field)
    check.seat.type(str(path))
    click_label(check, "Import JSON", VIEW_HEADER)
    check.seat.click(*field)
    check.seat.key("a", ("ctrl",))
    check.seat.key("BackSpace")


def stage_old_and_foreign(saved):
    capture = read(saved)
    foreign = {**capture, "capture_profile": str(uuid4())}
    old = {key: value for key, value in capture.items() if key != "capture_profile"}
    for timestamp, case, data in ((2, "foreign", foreign), (1, "old", old)):
        path = saved.parent / f"snapshot-{timestamp:019d}-{case}.json"
        path.write_text(json.dumps(data))


def check_fresh(check, requests, config, viewer, case):
    before = container_ids(config)
    open_and_check(check, requests, {title: "EMPTY" for title, _, _ in TABS}, viewer, case)
    fresh = container_ids(config) - before
    require(len(fresh) == 2 and fresh.isdisjoint({"identity-1", "identity-2"}),
            f"{case}: expected two fresh named containers not backed by existing storage, got {fresh}")
    print(f"PASS {case}: distinct fresh IDs {sorted(fresh)}", flush=True)


def expect_rejected_restore(check, profile, config, status):
    before_windows = browser_windows(check.seat)
    before_config = config.read_bytes()
    prefs = config.with_name("prefs.toml")
    before_prefs = prefs.read_bytes()
    before_jars = [set(root.iterdir()) for root in storage_roots(profile)]
    log = check.seat.out / "app.log"
    offset = log.stat().st_size
    click_label(check, "Open all windows")
    wait_for(status, lambda: f"Saved snapshots: {status}" in log.read_bytes()[offset:].decode() or None)
    require(browser_windows(check.seat) == before_windows, "Rejected restore created a window or tab")
    require(config.read_bytes() == before_config, "Rejected restore changed containers configuration")
    require(prefs.read_bytes() == before_prefs, "Rejected restore changed preferences")
    require([set(root.iterdir()) for root in storage_roots(profile)] == before_jars,
            "Rejected restore created a storage or cache directory")
    return before_config


def check_invalid_panel(check, profile, config, captured):
    snapshot = read(captured)
    snapshot["panels"][0]["id"] = (1 << 64) - 1
    fixture = check.seat.out / "invalid-panel.json"
    fixture.write_text(json.dumps(snapshot))
    import_from(check, fixture)
    expect_count(profile, 2)
    expect_rejected_restore(check, profile, config, "Invalid saved panel ID")
    remove_current(check, profile, 1)
    print("PASS invalid panel: no windows, configuration changes, or new jars", flush=True)


def check_conflict(check, profile, config, source, captured, requests):
    capture = read(captured)
    capture["windows"] = [next(win for win in capture["windows"] if win["tabs"][0]["container"] == "beta")]
    capture["windows"][0]["tabs"][0].update(
        url=requests.probe("Maple", assigned=True, tag="conflict"), title="Maple")
    fixture = check.seat.out / "conflict.json"
    fixture.write_text(json.dumps(capture))
    focus(check.seat, source)
    open_viewer(check)
    import_from(check, fixture)
    expect_count(profile, 2)
    before_config = expect_rejected_restore(
        check, profile, config, "Snapshot restore conflicts with a container site rule")
    require(not any(entry["tag"] == "conflict" for entry in requests.entries),
            "Conflict sent a request in a normal window")
    click_label(check, "Open as private")
    private = window_id(check, "Maple", private=True)
    focus(check.seat, private)
    check.storage("EMPTY")
    requests.expect_one("conflict")
    require(config.read_bytes() == before_config, "Private restore changed named containers")
    print("PASS site-rule conflict: no request, window, configuration change, or new jar; private restore is empty", flush=True)


def restore(profile, out, requests, config, captured):
    with snapshot_seat(profile, out) as private:
        private.wait_for_window("browser")
        check = ContainersCheck(private, requests, profile)
        source = window_id(check, "New Tab")
        open_viewer(check)
        viewer = window_id(check, "Saved snapshots")
        existing = config.read_bytes()
        values = {title: "EMPTY" if container is None else value for title, container, value in TABS}
        open_and_check(check, requests, values, viewer, "same-profile capture after restart and rename")
        require(existing == config.read_bytes(), "Trusted restore rewrote the container configuration")
        import_from(check, captured)
        expect_count(profile, 4)
        check_fresh(check, requests, config, viewer, "native import of the local capture")
        remove_current(check, profile, 3)
        remove_current(check, profile, 2)
        check_fresh(check, requests, config, viewer, "foreign provenance")
        remove_current(check, profile, 1)
        check_fresh(check, requests, config, viewer, "legacy snapshot without provenance")
        check_invalid_panel(check, profile, config, captured)
        check_conflict(check, profile, config, source, captured, requests)
        focus(private, source)
        stop(check)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out.resolve()
    profile = out / "profile"
    with fixture_server(out) as requests:
        config_dir = seed_profile(profile, requests)
        captured = capture(profile, out / "capture", requests)
        source = out / "native-source.json"
        source.write_bytes(captured.read_bytes())
        stage_old_and_foreign(captured)
        config = config_dir / "containers.toml"
        config.write_text(CONFIG.replace('id = "beta"\nname = "Twin"', 'id = "beta"\nname = "Renamed"'))
        (config_dir / "prefs.toml").write_text(PREFS.format("false"))
        sentinels = []
        for index, root in enumerate(storage_roots(profile), 1):
            sentinel = root / f"identity-{index}" / "sentinel"
            sentinel.parent.mkdir()
            sentinel.write_text("unchanged")
            sentinels.append(sentinel)
        restore(profile, out / "restart", requests, config, source)
        require(all(path.read_text() == "unchanged" for path in sentinels), "Restore changed old jar paths")
        print("PASS preserved orphan data and cache paths", flush=True)


if __name__ == "__main__":
    main()
