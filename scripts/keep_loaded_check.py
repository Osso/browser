"""Check Keep loaded / Allow unloading in a private Wayland seat.

Build browser and vpointer into CARGO_TARGET_DIR first. Run:
    python scripts/keep_loaded_check.py OUT [--binary PATH]
All pages are localhost fixtures and the idle delay is a real minute.
"""

import argparse
import json
import time
from contextlib import contextmanager
from pathlib import Path
from threading import Thread

from layout import PAGE_MIDDLE, STYLE
from seat import TARGET, Seat
from session_check import (
    SessionProbe,
    active_title,
    close_window,
    profile_env,
    session_path,
    wait_until,
    window_state,
)
from sidebar_check import require
from tab_menu_check import RETIRED, DocumentServer

TABS = ("Atlas", "Birch", "Cedar", "Delta")
IDLE_SECONDS = 60


def set_prefs(profile, idle_minutes):
    prefs = profile / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(
        '"tabs.discard_folded" = true\n'
        '"tabs.discard_folded_delay" = 250\n'
        '"tabs.discard_folded_delay_unit" = "ms"\n'
        # Select only the clicked tabs in the mixed manual unload case.
        '"mouse.ctrlSelAct" = false\n'
        f'"tabs.auto_sleep_minutes" = {idle_minutes}\n'
    )


def seed(profile, server):
    # Atlas has two children. Delta is an independent, initially lazy tab.
    tabs = [
        {
            "id": index,
            "panel": "tabs",
            "title": title,
            "url": server.url(title),
            "parent": 100 if title in ("Birch", "Cedar") else None,
        }
        for index, title in enumerate(TABS, start=100)
    ]
    session = session_path(profile)
    session.parent.mkdir(parents=True)
    session.write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_panel": "tabs",
                        "active_tab": 100,
                        "panels": [{"id": "tabs", "active_tab": 100}],
                        "tabs": tabs,
                    }
                ]
            }
        )
    )


@contextmanager
def launch(binary, out, profile, server):
    env = dict(profile_env(profile), RUST_LOG="browser=debug,warn")
    with Seat([str(binary)], out, scale=1, env=env) as private:
        private.wait_for_window("browser", timeout=45)
        probe = SessionProbe(private, server)
        probe.page("Atlas document")
        yield probe
        close_window(private, out)


def counts(probe):
    return {title: probe.server.count(title) for title in TABS}


def expect_counts(probe, expected):
    actual = counts(probe)
    require(actual == expected, f"expected document requests {expected}, got {actual}")


def mark(probe, title, label, active):
    probe.context(probe.row(title), first=label)
    probe.choose(label)
    probe.seat.move(*PAGE_MIDDLE)
    probe.page(f"{active} document")


def tab_id(profile, title):
    return next(
        tab["id"] for tab in window_state(profile)["tabs"] if tab["title"] == title
    )


def wait_active(profile, title):
    wait_until(
        lambda: active_title(window_state(profile)) == title,
        f"session did not record {title} as active",
    )


def retired_since(probe, offset):
    return [int(tab) for tab in RETIRED.findall(probe.engine_log()[offset:])]


def check_retired(probe, offset, expected):
    require(
        retired_since(probe, offset) == expected,
        f"expected retired tabs {expected}, got {retired_since(probe, offset)}; see {probe.log_path}",
    )


def mark_active_and_lazy(probe, profile):
    expect_counts(probe, {"Atlas": 1, "Birch": 0, "Cedar": 0, "Delta": 0})
    probe.activate("Birch")
    mark(probe, "Birch", "Keep loaded", "Birch")
    probe.activate("Cedar")
    before = counts(probe)
    require(before["Delta"] == 0, "Delta loaded before the background mark")
    mark(probe, "Delta", "Keep loaded", "Cedar")
    probe.expect_load("Delta", before["Delta"])
    wait_active(profile, "Cedar")
    expect_counts(probe, dict(before, Delta=before["Delta"] + 1))
    probe.activate("Delta")
    expect_counts(probe, dict(before, Delta=before["Delta"] + 1))
    probe.activate("Atlas")
    wait_active(profile, "Atlas")
    print(
        "PASS active tab marked; lazy background tab woke without selection", flush=True
    )


def check_manual_unload(probe, profile):
    before = counts(probe)
    cedar = tab_id(profile, "Cedar")
    offset = len(probe.engine_log())
    probe.modified_click("Birch", "ctrl")
    probe.modified_click("Cedar", "ctrl")
    for title in TABS:
        probe.selected(title, title in ("Birch", "Cedar"))
    probe.context(probe.row("Cedar"), first="Copy URLs")
    probe.choose("Unload")
    probe.retired(offset, [cedar])
    probe.page("Atlas document")
    probe.activate("Birch")
    expect_counts(probe, before)
    probe.activate("Cedar")
    probe.expect_load("Cedar", before["Cedar"])
    probe.activate("Atlas")
    expect_counts(probe, dict(before, Cedar=before["Cedar"] + 1))
    check_retired(probe, offset, [cedar])
    print("PASS mixed manual unload retired only the ordinary tab", flush=True)


def check_fold_unload(probe, profile):
    before = counts(probe)
    cedar = tab_id(profile, "Cedar")
    offset = len(probe.engine_log())
    x = STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2
    at = (x, probe.row("Atlas")[1])
    probe.seat.click(*at)
    probe.seat.move(*PAGE_MIDDLE)
    probe.rows("Atlas", "Delta")
    probe.retired(offset, [cedar])
    probe.seat.click(*at)
    probe.seat.move(*PAGE_MIDDLE)
    probe.rows(*TABS)
    probe.activate("Birch")
    expect_counts(probe, before)
    probe.activate("Atlas")
    check_retired(probe, offset, [cedar])
    print(
        "PASS folding retired only the ordinary child; marked child stayed live",
        flush=True,
    )


def check_restore(probe, before):
    for title in ("Birch", "Delta"):
        probe.expect_load(title, before[title])
        probe.context(probe.row(title), first="Allow unloading")
        probe.seat.key("Escape")
        probe.no_menu("marked-after-restore")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Atlas document")
    expect_counts(
        probe,
        dict(
            before,
            Atlas=before["Atlas"] + 1,
            Birch=before["Birch"] + 1,
            Delta=before["Delta"] + 1,
        ),
    )
    print(
        "PASS restart loaded marked background tabs but not ordinary Cedar", flush=True
    )


def check_idle_unload(probe, profile):
    # Give both marked tabs a real background age, not just a startup view.
    before = counts(probe)
    probe.activate("Birch")
    probe.activate("Delta")
    expect_counts(probe, before)
    probe.activate("Cedar")
    background = time.monotonic()
    probe.activate("Atlas")
    wait_active(profile, "Atlas")
    expect_counts(probe, dict(before, Cedar=before["Cedar"] + 1))
    before = counts(probe)
    cedar = tab_id(profile, "Cedar")
    # Require the ordinary tab to survive most of the configured minute.
    while time.monotonic() < background + IDLE_SECONDS - 5:
        require(probe.seat.alive(), f"private seat exited; see {probe.log_path}")
        check_retired(probe, 0, [])
        time.sleep(0.25)
    retired = wait_until(
        lambda: retired_since(probe, 0),
        f"ordinary Cedar did not unload after a real idle minute; see {probe.log_path}",
        timeout=IDLE_SECONDS + 20,
        interval=0.25,
    )
    require(retired == [cedar], f"expected only Cedar to sleep, got {retired}")
    # Reactivating both protected tabs must not request a fresh document.
    probe.activate("Birch")
    probe.activate("Delta")
    probe.activate("Atlas")
    expect_counts(probe, before)
    check_retired(probe, 0, [cedar])
    print("PASS idle sleep retired only the ordinary background tab", flush=True)


def allow_unloading(probe, profile):
    before = counts(probe)
    for title in ("Birch", "Delta"):
        mark(probe, title, "Allow unloading", "Atlas")
        probe.context(probe.row(title), first="Keep loaded")
        probe.seat.key("Escape")
        probe.no_menu("unmarked")
    expect_counts(probe, before)
    birch = tab_id(profile, "Birch")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch"))
    probe.choose("Unload")
    probe.retired(offset, [birch])
    probe.page("Atlas document")
    probe.activate("Birch")
    probe.expect_load("Birch", before["Birch"])
    probe.activate("Atlas")
    expect_counts(probe, dict(before, Birch=before["Birch"] + 1))
    print(
        "PASS Allow unloading restored manual unload and on-selection wake", flush=True
    )


def check_lazy_again(probe, before):
    for title in ("Birch", "Delta"):
        probe.context(probe.row(title), first="Keep loaded")
        probe.seat.key("Escape")
        probe.no_menu("unmarked-after-restore")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Atlas document")
    expected = dict(before, Atlas=before["Atlas"] + 1)
    expect_counts(probe, expected)
    for title in ("Birch", "Delta"):
        probe.activate(title)
        expected[title] += 1
        expect_counts(probe, expected)
    print("PASS unmarked tabs remained lazy after the next restart", flush=True)


def exercise(binary, out, server):
    profile = out / "profile"
    seed(profile, server)
    set_prefs(profile, idle_minutes=0)
    with launch(binary, out / "mark", profile, server) as probe:
        mark_active_and_lazy(probe, profile)
        check_manual_unload(probe, profile)
        check_fold_unload(probe, profile)
    before = {title: server.count(title) for title in TABS}

    set_prefs(profile, idle_minutes=1)
    with launch(binary, out / "restore", profile, server) as probe:
        check_restore(probe, before)
        check_idle_unload(probe, profile)
        allow_unloading(probe, profile)
    before = {title: server.count(title) for title in TABS}

    set_prefs(profile, idle_minutes=0)
    with launch(binary, out / "unmarked", profile, server) as probe:
        check_lazy_again(probe, before)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(args.binary.resolve(strict=True), out, server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
