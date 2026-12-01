"""Check container identity and destination glyphs in the private Wayland seat.

Build browser and vpointer, then run:
    python scripts/tab_container_menu_check.py OUT [--binary PATH]
OUT must not exist. The test uses its own profiles and local HTTP fixtures.
"""

import argparse
from collections import Counter
from functools import cache
from io import BytesIO
import json
from pathlib import Path
from threading import Thread

from PIL import Image

from layout import MENU_ROW_HEIGHT, MENU_TOOL_HEIGHT, MENU_WIDTH, ROOT, seat_px
from private_windows_check import window_id
from seat import TARGET, Seat
from sidebar_check import command, require
from tab_menu_check import DocumentServer, Probe, menu_crop, text_positions
from windows_check import expect_exit, focus

# The active tab and the inactive source start with different assignments.
AMBER, OCEAN = "Amber", "Ocean"
GLYPHS = {
    AMBER: ("fingerprint", (255, 159, 0)),
    OCEAN: ("briefcase", (55, 173, 255)),
}
CONTAINERS = """[[container]]
id = "amber"
name = "Amber"
color = "orange"
icon = "fingerprint"

[[container]]
id = "ocean"
name = "Ocean"
color = "blue"
icon = "briefcase"
"""
NO_CONTAINER = "No container"
MIXED = "Mixed containers"
MASK_SIZE = 16


def seed_profile(out, server, *, icons):
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(CONTAINERS)
    (config / "prefs.toml").write_text(
        '"sidebar.color_scheme" = "dark"\n'
        '"mouse.ctrlSelAct" = false\n'
        f'"menu.show_icons" = {str(icons).lower()}\n'
    )
    tabs = [
        {
            "id": index,
            "panel": "tabs",
            "url": url,
            "title": title,
            "container": container,
        }
        for index, (title, url, container) in enumerate(
            [
                ("Atlas", server.url("Atlas"), "ocean"),
                ("Birch", server.url("Birch"), "amber"),
                ("Cedar", server.url("Cedar"), None),
                ("Delta", "about:config", None),
            ],
            start=1,
        )
    ]
    window = {
        "active_panel": "tabs",
        "active_tab": 1,
        "tabs": tabs,
        "panels": [{"id": "tabs", "active_tab": 1}],
    }
    session = out / "data/browser/session.json"
    session.parent.mkdir(parents=True)
    session.write_text(json.dumps({"windows": [window]}))
    return session


def normalized_mask(mask):
    bounds = mask.point(lambda value: 255 if value >= 80 else 0).getbbox()
    if bounds is None:
        return set()
    normalized = mask.crop(bounds).resize(
        (MASK_SIZE, MASK_SIZE), Image.Resampling.BILINEAR
    )
    return {
        index
        for index, value in enumerate(normalized.get_flattened_data())
        if value >= 100
    }


@cache
def expected_mask(icon):
    asset = ROOT / "assets/icons" / f"{icon}.svg"
    png = command(
        "magick", "-background", "none", "-size", "64x64", str(asset), "png:-"
    )
    with Image.open(BytesIO(png)) as raster:
        return normalized_mask(raster.convert("RGBA").getchannel("A"))


def text_box(box, *, has_glyph):
    x, y, width, height = box
    # Do not let OCR include the glyph in a word's bounding box.
    offset = seat_px(23) if has_glyph else 0
    return x + offset, y, width - offset, height


def gutter(image, box, text):
    """Crop only the row left of its first letter, not the pointer or adjacent rows."""
    x, y = text
    # text_positions offsets the left edge of the OCR word by three pixels.
    left, right = box[0] + seat_px(1), x - seat_px(5)
    half = seat_px(11)
    if right <= left:
        return Image.new("RGB", (0, 0))
    with Image.open(image) as screen:
        return screen.crop((left, y - half, right, y + half + 1)).convert("RGB")


def count_color(pixels, color):
    return sum(max(abs(a - b) for a, b in zip(rgb, color)) <= 12 for rgb in pixels)


def check_glyph(image, box, position, expected):
    strip = gutter(image, box, position)
    pixels = strip.get_flattened_data()
    if expected is None:
        slot_x = box[0] + seat_px(27)
        slot = gutter(image, box, (slot_x, position[1])).get_flattened_data()
        require(
            all(count_color(slot, color) < 4 for _, color in GLYPHS.values()),
            f"unexpected colored icon at {position}; see {image}",
        )
        background = Counter(pixels).most_common(1)
        if background:
            ((base, _),) = background
            ink = sum(max(abs(a - b) for a, b in zip(rgb, base)) > 35 for rgb in pixels)
            require(ink < 5, f"unexpected icon before text at {position}; see {image}")
        return {"glyph": None}

    icon, color = GLYPHS[expected]
    full_color = count_color(pixels, color)
    require(
        full_color >= 4,
        f"missing configured {expected} color {color} at {position}; see {image}",
    )
    mask = Image.new("L", strip.size)
    mask.putdata([max(rgb) - min(rgb) for rgb in pixels])
    actual = normalized_mask(mask)
    scores = {}
    for other, _ in GLYPHS.values():
        shape = expected_mask(other)
        scores[other] = round(len(actual & shape) / len(actual | shape), 3)
    strongest_other = max(score for name, score in scores.items() if name != icon)
    require(
        scores[icon] >= 0.55 and scores[icon] >= strongest_other + 0.10,
        f"expected {icon} at {position}, got shape scores {scores}; see {image}",
    )
    return {
        "glyph": icon,
        "rgb": color,
        "color_pixels": full_color,
        "shape_scores": scores,
    }


def open_tab_menu(probe, title):
    probe.anchor = probe.row(title)
    probe.seat.click(*probe.anchor, button="right")


def check_header(probe, stage, label, glyph=None, *, icons=True):
    def observe(image):
        box = menu_crop(image, probe.anchor[0])
        if box is None:
            return None
        # The default layout puts quick-action buttons and a divider above the text rows.
        toolbar = MENU_TOOL_HEIGHT + seat_px(5) if icons else 0
        first_row = (box[0], box[1] + toolbar, box[2], MENU_ROW_HEIGHT + seat_px(4))
        matches = text_positions(
            image, label, text_box(first_row, has_glyph=glyph is not None), psm=7
        )
        if not matches:
            return None
        return {
            "label": label,
            "point": matches[0],
            **check_glyph(image, box, matches[0], glyph),
        }

    # There is no pointer move between the right click and this screenshot.
    probe.wait(stage, observe)


def check_no_header(probe, stage):
    def observe(image):
        box = menu_crop(image, probe.anchor[0])
        if box is None or not text_positions(image, "Duplicate", box, psm=6):
            return None
        for label in ("Container:", NO_CONTAINER, MIXED):
            require(
                not text_positions(image, label, box, psm=6),
                f"unexpected {label!r}; see {image}",
            )
        return {"container_header": False}

    probe.wait(stage, observe)


def check_destinations(probe, stage, expected, omitted, *, icons):
    probe.submenu("Reopen in")

    def observe(image):
        box = menu_crop(image, probe.anchor[0] + MENU_WIDTH)
        if box is None:
            return None

        def locate(label):
            area = text_box(box, has_glyph=icons and label in GLYPHS)
            return text_positions(image, label, area, psm=6)

        points = {label: locate(label) for label in expected}
        if any(not positions for positions in points.values()):
            return None
        require(
            not locate(omitted),
            f"single-tab source {omitted!r} offered as a destination; see {image}",
        )
        return {
            label: {
                "point": positions[0],
                **check_glyph(
                    image,
                    box,
                    positions[0],
                    label if icons and label in GLYPHS else None,
                ),
            }
            for label, positions in points.items()
        }

    return probe.wait(stage, observe)


def check_identity(probe, session):
    probe.page("Atlas document")
    open_tab_menu(probe, "Birch")
    check_header(probe, "inactive-birch", "Container: Amber", AMBER)
    active = json.loads(probe.seat.run("niri", "msg", "--json", "focused-window"))[
        "title"
    ]
    require(
        "Atlas" in active and probe.server.count("Birch") == 0,
        f"right-click did not leave Atlas active and Birch unloaded: {active}",
    )
    probe.observations["active-after-right-click"] = active
    destinations = check_destinations(
        probe, "birch-destinations", (OCEAN, NO_CONTAINER), AMBER, icons=True
    )
    probe.seat.click(*destinations[OCEAN]["point"])
    probe.no_menu(OCEAN)

    open_tab_menu(probe, "Birch")
    check_header(probe, "birch-changed-to-ocean", "Container: Ocean", OCEAN)
    check_destinations(
        probe,
        "birch-destinations-after-change",
        (AMBER, NO_CONTAINER),
        OCEAN,
        icons=True,
    )
    probe.seat.key("Escape")
    open_tab_menu(probe, "Cedar")
    check_header(probe, "unassigned-cedar", NO_CONTAINER)
    check_destinations(
        probe, "cedar-two-glyphs", (AMBER, OCEAN), NO_CONTAINER, icons=True
    )
    probe.seat.key("Escape")

    for title in ("Birch", "Cedar"):
        probe.modified_click(title, "ctrl")
        probe.selected(title, True)
    open_tab_menu(probe, "Birch")
    check_header(probe, "mixed-selection", MIXED)
    probe.seat.key("Escape")
    probe.seat.click(*probe.row("Atlas"))  # Clear the mixed selection.
    open_tab_menu(probe, "Delta")
    check_no_header(probe, "internal-tab-no-header")
    probe.seat.key("Escape")

    probe.seat.key("p", ("ctrl", "shift"))
    private = window_id(probe, "New Tab", private=True)
    focus(probe.seat, private)
    url = probe.server.url("Birch")
    probe.seat.key("l", ("ctrl",))
    probe.seat.type(url)
    # Check the address before submitting it so a partial URL cannot start a search.
    probe.seat.key("a", ("ctrl",))
    probe.seat.key("c", ("ctrl",))
    probe.paste(url)
    probe.seat.key("Return")
    probe.page("Birch document")
    require(
        window_id(probe, "Birch", private=True) == private,
        "Birch did not open in the private window",
    )
    probe.observations["private-window-id"] = private
    open_tab_menu(probe, "Birch")
    check_no_header(probe, "private-web-tab-no-header")
    probe.seat.key("Escape")
    probe.seat.key("q", ("ctrl", "shift"))
    expect_exit(probe)
    tabs = json.loads(session.read_text())["windows"][0]["tabs"]
    assignments = {tab["title"]: tab["container"] for tab in tabs}
    require(
        assignments.get("Birch") == "ocean" and assignments.get("Atlas") == "ocean",
        f"the selected destination did not change Birch while leaving Atlas alone: {assignments}",
    )
    require("Cedar" in assignments and assignments["Cedar"] is None, assignments)
    probe.observations["saved-assignments"] = assignments


def check_icons_disabled(probe, _session):
    probe.page("Atlas document")
    open_tab_menu(probe, "Birch")
    check_header(probe, "header-without-graphic", "Container: Amber", icons=False)
    probe.seat.key("Escape")
    open_tab_menu(probe, "Cedar")
    check_header(probe, "unassigned-without-graphic", NO_CONTAINER, icons=False)
    check_destinations(
        probe,
        "destinations-without-graphics",
        (AMBER, OCEAN),
        NO_CONTAINER,
        icons=False,
    )


def run_case(binary, server, out, *, icons, check):
    session = seed_profile(out, server, icons=icons)
    with Seat([str(binary)], out, scale=1.0) as seat:
        seat.wait_for_window("browser")
        probe = Probe(seat, server)
        try:
            check(probe, session)
        finally:
            (out / "observations.json").write_text(
                json.dumps(probe.observations, indent=2) + "\n"
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir()
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            run_case(
                args.binary.resolve(),
                server,
                out / "icons-on",
                icons=True,
                check=check_identity,
            )
            run_case(
                args.binary.resolve(),
                server,
                out / "icons-off",
                icons=False,
                check=check_icons_disabled,
            )
        finally:
            server.shutdown()
    print(f"PASS tab container identity and destination graphics; evidence: {out}")


if __name__ == "__main__":
    main()
