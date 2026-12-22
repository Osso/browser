"""Check real one-minute background auto-sleep on a private Wayland seat.

Build the integrated browser and the vpointer example in an approved target.
Run: python scripts/idle_sleep_check.py OUT [--binary PATH]
Set CARGO_TARGET_DIR if vpointer is in the approved worktree target.
"""

import argparse
import json
import os
import time
from pathlib import Path

from containers_check import ContainersCheck, fixture_server
from layout import FIRST_PINNED_TILE
from seat import TARGET, VPOINTER, Seat
from session_check import wait_until, window_state
from sidebar_check import require
from tab_menu_check import CONTAINER_PROFILE, RETIRED, Probe

IDLE_SECONDS = 60
IDENTITY = "WORKVALUE"
COOKIE = f"identity={IDENTITY}"
ATLAS_RECEIPT = 4242
CANONICAL_TARGET = Path("/syncthing/Sync/Projects/desktop-apps/browser/target")
WORKTREE_TARGET = Path("/home/osso/.worktrees/target-idle-sleep")


def approved_executable(path):
    resolved = path.resolve(strict=True)
    require(
        any(
            resolved.is_relative_to(root)
            for root in (CANONICAL_TARGET, WORKTREE_TARGET)
        ),
        f"executable is outside the approved targets: {resolved}",
    )
    require(
        resolved.is_file()
        and resolved.stat().st_uid == os.getuid()
        and os.access(resolved, os.X_OK),
        f"expected a user-owned executable: {resolved}",
    )
    return resolved


def seed_profile(profile, requests):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text('"tabs.auto_sleep_minutes" = 1\n')
    (config / "containers.toml").write_text(CONTAINER_PROFILE)
    tabs = [
        {
            "id": index,
            "panel": "tabs",
            "title": title,
            "url": requests.probe(title, tag=tag, **query),
            "container": container,
            "pinned": pinned,
        }
        for index, (title, tag, query, container, pinned) in enumerate(
            [
                ("Cedar", "pinned", {}, None, True),
                ("Atlas", "seed", {"set": IDENTITY}, "work", False),
                ("Birch", "active", {}, None, False),
            ],
            start=1,
        )
    ]
    window = {
        "active_panel": "tabs",
        "active_tab": 2,
        "panels": [{"id": "tabs", "active_tab": 2}],
        "tabs": tabs,
    }
    session = profile / "data/browser/session.json"
    session.parent.mkdir(parents=True)
    session.write_text(json.dumps({"windows": [window]}))


def expect_active(profile, title):
    def selected():
        window = window_state(profile)
        return (
            window
            if any(
                tab["id"] == window["active_tab"] and tab["title"] == title
                for tab in window["tabs"]
            )
            else None
        )

    return wait_until(
        selected, f"{title}: tab did not become active in the private session"
    )


def atlas_cookies(requests):
    return [entry["cookie"] for entry in requests.entries if entry["tag"] == "atlas"]


def load_three_tabs(probe, storage, requests):
    private = probe.seat
    storage.storage(IDENTITY)  # The first page seeds Work, never the wake URL.
    url = requests.probe("Atlas", tag="atlas", receipt=ATLAS_RECEIPT)
    private.key("l", ("ctrl",))
    private.type(url)
    # Verify the address before Return so partial virtual-key input cannot search.
    private.key("a", ("ctrl",))
    private.key("c", ("ctrl",))
    probe.paste(url)
    private.key("Return")
    storage.storage(IDENTITY, receipt=ATLAS_RECEIPT)
    atlas_row = probe.row("Atlas")
    birch_row = probe.row("Birch")

    private.click(*FIRST_PINNED_TILE)
    first_background = time.monotonic()
    expect_active(private.out, "Cedar")
    storage.storage("EMPTY")
    requests.expect_one("pinned")

    private.click(*birch_row)
    active = expect_active(private.out, "Birch")
    storage.storage("EMPTY")
    requests.expect_one("active")
    requests.expect_one("atlas", cookie=COOKIE)
    atlas = next(tab for tab in active["tabs"] if tab["title"] == "Atlas")
    require(
        atlas["url"] == url and atlas["container"] == "work",
        f"wrong initial Atlas: {atlas}",
    )
    return atlas, atlas_row, birch_row, first_background


def retired_tabs(probe):
    log = probe.engine_log()
    require(
        "cannot unload active tab" not in log,
        f"engine rejected an active-tab unload: {probe.log_path}",
    )
    return [int(tab) for tab in RETIRED.findall(log)]


def stay_live_through(probe, deadline, reason):
    while True:
        require(probe.seat.alive(), f"private seat exited: {probe.log_path}")
        retired = retired_tabs(probe)
        require(
            not retired,
            f"{reason}: WebKit retired tabs {retired}; see {probe.log_path}",
        )
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return
        time.sleep(min(remaining, 0.25))


def check_idle_timer(probe, requests, atlas, atlas_row, birch_row, first_background):
    private = probe.seat
    stay_live_through(
        probe, first_background + IDLE_SECONDS / 2, "before returning to Atlas"
    )
    require(
        time.monotonic() < first_background + IDLE_SECONDS,
        "missed the idle-clock reset window",
    )
    private.click(*atlas_row)
    expect_active(private.out, "Atlas")
    requests.expect_one("atlas", cookie=COOKIE)
    private.click(*birch_row)
    reset_background = time.monotonic()
    expect_active(private.out, "Birch")

    # Cross the original deadline with margin on both sides of the reset.
    stay_live_through(
        probe,
        reset_background + IDLE_SECONDS - 5,
        "after the original deadline but before the reset minute elapsed",
    )
    print("PASS returning before the deadline resets the idle clock", flush=True)

    def only_atlas_retired():
        require(private.alive(), f"private seat exited: {probe.log_path}")
        retired = retired_tabs(probe)
        if retired:
            require(
                retired == [atlas["id"]],
                f"expected only Atlas to unload, got {retired}",
            )
        return retired

    wait_until(
        only_atlas_retired,
        f"Atlas did not retire its WebKit view after a minute in the background; see {probe.log_path}",
        timeout=max(0, reset_background + IDLE_SECONDS + 20 - time.monotonic()),
        interval=0.25,
    )
    requests.expect_one("atlas", cookie=COOKIE)


def check_wake(probe, storage, requests, atlas, atlas_row, birch_row):
    private = probe.seat
    private.click(*atlas_row)
    restored = expect_active(private.out, "Atlas")
    wake = next(tab for tab in restored["tabs"] if tab["id"] == atlas["id"])
    require(
        wake["container"] == "work" and wake["url"] == atlas["url"],
        f"Atlas changed identity: {wake}",
    )
    wait_until(
        lambda: len(atlas_cookies(requests)) >= 2, "Atlas did not reload its URL"
    )
    # The wake URL reads document.cookie and localStorage without writing.
    storage.storage(IDENTITY, receipt=ATLAS_RECEIPT)
    private.screenshot("atlas-reloaded")

    # Activate both protected tabs: neither should need a network load on return.
    private.click(*FIRST_PINNED_TILE)
    expect_active(private.out, "Cedar")
    storage.storage("EMPTY")
    private.click(*birch_row)
    expect_active(private.out, "Birch")
    storage.storage("EMPTY")
    requests.expect_one("pinned")
    requests.expect_one("active")
    require(
        retired_tabs(probe) == [atlas["id"]],
        f"unexpected additional retirement; see {probe.log_path}",
    )
    require(
        atlas_cookies(requests) == [COOKIE, COOKIE],
        f"unexpected Atlas requests: {atlas_cookies(requests)}",
    )
    print(
        "PASS only the background tab unloaded its WebKit view; active and pinned tabs stayed live"
    )
    print(
        "PASS activating the background tab reloaded its URL in the same container with its cookie and localStorage"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    binary = approved_executable(args.binary)
    approved_executable(VPOINTER)
    out = args.out.resolve()
    profile = out / "seat"
    profile.mkdir(parents=True)
    with fixture_server(out) as requests:
        seed_profile(profile, requests)
        with Seat(
            [str(binary)], profile, scale=1, env={"RUST_LOG": "browser=debug,warn"}
        ) as private:
            private.wait_for_window("browser")
            probe = Probe(private, requests)
            storage = ContainersCheck(private, requests, profile)
            atlas, atlas_row, birch_row, first_background = load_three_tabs(
                probe, storage, requests
            )
            check_idle_timer(
                probe, requests, atlas, atlas_row, birch_row, first_background
            )
            check_wake(probe, storage, requests, atlas, atlas_row, birch_row)


if __name__ == "__main__":
    main()
