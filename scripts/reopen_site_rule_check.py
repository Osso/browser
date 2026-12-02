"""Check the Reopen in parent for a site-locked normal tab in a private seat.

Run: python scripts/reopen_site_rule_check.py OUT [--binary PATH]
OUT must not exist. Both sites use one loopback HTTP server.
"""

import argparse
import json
import re
import time
from pathlib import Path
from threading import Thread

from layout import MENU_ROW_HEIGHT, MENU_WIDTH, ROOT, seat_px
from seat import Seat
from sidebar_check import pixels, require
from tab_menu_check import DocumentServer, Probe, menu_crop, text_positions

CONFIG = """[[container]]
id = "work"
name = "Work"
color = "orange"
icon = "briefcase"
sites = ["localhost"]

[[container]]
id = "facebook"
name = "Facebook"
color = "blue"
icon = "fingerprint"
"""
PREFS = """"sidebar.color_scheme" = "dark"
"menu.show_disabled" = true
"menu.show_icons" = false
"menu.tab_layout" = '["duplicate","reopen","copy_urls"]'
"""
TAB = 1
PARK = (850, 600)


def seed(out, url):
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(CONFIG)
    (config / "prefs.toml").write_text(PREFS)
    tab = {"id": TAB, "panel": "tabs", "url": url, "title": "Atlas"}
    window = {
        "active_panel": "tabs",
        "active_tab": TAB,
        "tabs": [tab],
        "panels": [{"id": "tabs", "active_tab": TAB}],
    }
    session = out / "data/browser/session.json"
    session.parent.mkdir(parents=True)
    session.write_text(json.dumps({"windows": [window]}))


def expect_identity(probe, stage, tab, offset, container):
    event = f'ContainerChanged {{ tab: {tab}, container: Some("{container}") }}'
    probe.wait(stage, lambda _: event if event in probe.engine_log()[offset:] else None)


def root_menu(probe, title, identity):
    probe.context(probe.row(title))
    probe.menu_item(f"Container: {identity}")
    before = probe.menu_item("Duplicate")
    after = probe.menu_item("Copy URL")
    require(
        abs(after[1] - before[1] - 2 * MENU_ROW_HEIGHT) <= 2, "missing Reopen in row"
    )
    parent = (before[0], (before[1] + after[1]) // 2)
    probe.seat.move(*PARK)

    def visible(image):
        box = (
            parent[0] - 4,
            parent[1] - MENU_ROW_HEIGHT // 2,
            seat_px(100),
            MENU_ROW_HEIGHT,
        )
        return parent if text_positions(image, "Reopen in", box, psm=7) else None

    probe.wait(f"{title}-parent-visible", visible)
    return before, parent, after


def row_background(probe, image, point):
    # The right-hand interior is clear of the text and submenu arrow.
    x = probe.anchor[0] + MENU_WIDTH - seat_px(30)
    return pixels(image, (x, point[1], 1, 1))[0]


def text_contrast(probe, image, point):
    x, y = point
    box = (x - 4, y - seat_px(10), seat_px(95), seat_px(20))
    base = max(row_background(probe, image, point))
    return max(max(rgb) - base for rgb in pixels(image, box))


def capture(probe, stage):
    # Negative checks must observe the settled UI, not the pre-input frame.
    time.sleep(0.45)
    return probe.seat.screenshot(stage)


def menu_state(probe, stage, rows):
    image = capture(probe, stage)
    root = menu_crop(image, probe.anchor[0]) is not None
    child = menu_crop(image, probe.anchor[0] + MENU_WIDTH) is not None
    backgrounds = [row_background(probe, image, point) for point in rows]
    state = {"root": root, "child": child, "backgrounds": backgrounds}
    probe.observations[stage] = state
    return state


def check_locked(probe, failures):
    rows = root_menu(probe, "Cedar", "Work")
    _, parent, _ = rows
    image = capture(probe, "locked-parent-idle")
    contrast = text_contrast(probe, image, parent)
    base = row_background(probe, image, parent)
    probe.observations["locked-parent-idle"] = {
        "contrast": contrast,
        "background": base,
    }

    for action in ("hover", "click"):
        if action == "hover":
            probe.seat.move(*parent)
        else:
            probe.seat.click(*parent)
        state = menu_state(probe, f"locked-{action}", rows)
        if not state["root"] or state["child"] or state["backgrounds"][1] != base:
            failures.append(f"locked {action} opened or highlighted Reopen in: {state}")
        probe.seat.key("Escape")
        rows = root_menu(probe, "Cedar", "Work")

    # The browser's default menu-selection command is Alt+Down.
    probe.seat.key("Down", ("alt",))
    first = menu_state(probe, "locked-keyboard-first", rows)
    highlight = first["backgrounds"][0]
    require(
        first["root"] and not first["child"] and highlight != base,
        "Down did not select Duplicate",
    )
    probe.seat.key("Down", ("alt",))
    second = menu_state(probe, "locked-keyboard-next", rows)
    if (
        not second["root"]
        or second["child"]
        or second["backgrounds"] != [base, base, highlight]
    ):
        failures.append(f"keyboard Down did not skip Reopen in to Copy URL: {second}")
    probe.seat.key("Escape")
    probe.seat.move(*PARK)
    probe.page("Cedar document")
    probe.rows("Cedar")
    return contrast


def check_allowed(probe, tab, locked_contrast, failures):
    probe.navigate("Atlas")
    probe.rows("Atlas")
    _, parent, _ = root_menu(probe, "Atlas", "Work")
    image = capture(probe, "allowed-parent-idle")
    contrast = text_contrast(probe, image, parent)
    probe.observations["allowed-parent-idle"] = {"contrast": contrast}
    require(
        contrast > 80, f"enabled Reopen in text has insufficient contrast: {contrast}"
    )
    if not 0 < locked_contrast <= contrast * 0.65:
        failures.append(
            f"locked parent not visibly dimmed: {locked_contrast} vs {contrast}"
        )

    probe.seat.move(*parent)
    destination = probe.menu_item("Facebook", depth=1)
    offset = len(probe.engine_log())
    loads = probe.server.count("Atlas")
    probe.seat.click(*destination)
    probe.no_menu("Facebook")
    expect_identity(probe, "facebook-identity-change", tab, offset, "facebook")
    probe.expect_load("Atlas", loads)
    probe.seat.move(*PARK)
    probe.page("Atlas document")
    probe.rows("Atlas")
    root_menu(probe, "Atlas", "Facebook")
    probe.seat.key("Escape")
    print(
        "PASS unassigned loopback tab reopened in Facebook (same tab ID and visible menu identity)",
        flush=True,
    )


def run(probe, server):
    probe.page("Atlas document")
    probe.rows("Atlas")
    # Restored session IDs need not be the engine's runtime tab IDs.
    match = re.search(r'Title \{ tab: (\d+), title: "Atlas" \}', probe.engine_log())
    require(match is not None, "missing initial Atlas tab identity in app.log")
    tab = int(match[1])
    offset = len(probe.engine_log())
    probe.navigate_url(server.url("Cedar").replace("127.0.0.1", "localhost"))
    probe.page("Cedar document")
    probe.rows("Cedar")
    expect_identity(probe, "assigned-site-routed-to-work", tab, offset, "work")
    failures = []
    contrast = check_locked(probe, failures)
    check_allowed(probe, tab, contrast, failures)
    require(not failures, "\n".join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir()
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            seed(out, server.url("Atlas"))
            with Seat(
                [str(args.binary.resolve())],
                out,
                scale=1.0,
                env={"RUST_LOG": "browser=debug,warn"},
            ) as seat:
                seat.wait_for_window("browser")
                probe = Probe(seat, server)
                try:
                    run(probe, server)
                finally:
                    (out / "observations.json").write_text(
                        json.dumps(probe.observations, indent=2) + "\n"
                    )
        finally:
            server.shutdown()
    print(f"PASS site-locked Reopen in parent; evidence: {out}")


if __name__ == "__main__":
    main()
