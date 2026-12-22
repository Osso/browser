"""Exercise the Sidebery sidebar using a private scale-1 Wayland seat.

Build: cargo build --bin browser --example vpointer
Run: python scripts/sidebar_check.py OUT_DIR [--binary PATH]
Each numbered case starts with fresh browser data and preserves screenshots,
OCR observations and app.log. No external pages or host input are needed.
"""

import argparse
import json
import os
import subprocess
import time
from pathlib import Path

from seat import Seat, read_image_text, serve_fixtures
from layout import (SIDEBAR_WIDTH as SIDEBAR, TAB_PITCH as PITCH, NAV_BUTTON, NAV_HEIGHT, GRID_GAP,
                    GRID_INSET, HIDDEN_PANELS_BUTTON, PINNED_SIZE, SIDEBAR_TOP, TAB_LIST_TOP,
                    panel_nav_count_box)

ROOT = Path(__file__).resolve().parent.parent
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
TITLES = {"Atlas", "Birch", "Cedar", "Delta", "Ember", "Maple"}
TABS = (55, 173, 255)
REDDIT = (192, 113, 252)
PARK = (850, 600)
# Root titles start at x=31. Leaving out the favicon, fold chevron and row outline edges
# keeps OCR from fusing them into the title of a drop-target row.
TITLE_COLUMN = (26, SIDEBAR - 34)


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def command(*args, input=None):
    return subprocess.run(args, input=input, capture_output=True, check=True).stdout


def crop(image, box, factor=1):
    x, y, w, h = box
    return command(
        "magick", str(image), "-crop", f"{w}x{h}+{x}+{y}", "+repage",
        "-resize", f"{factor * 100}%", "png:-",
    )


def text_crop(image, box, factor):
    """OCR loses a title on the active tab's gradient, so sidebar text becomes dark on white.

    The filter would hollow out the large headings of a page.
    """
    x, y, w, h = box
    if x >= SIDEBAR:
        return crop(image, box, factor)
    return command(
        "magick", str(image), "-crop", f"{w}x{h}+{x}+{y}", "+repage", "-alpha", "off",
        "-colorspace", "gray",
        "(", "+clone", "-statistic", "median", "21x21", ")",
        "-compose", "difference", "-composite", "-level", "0,50%", "-negate",
        "-resize", f"{factor * 100}%", "png:-",
    )


def words(image, box, factor=3, psm=11):
    data = read_image_text(image, "--psm", str(psm), "tsv", crop=text_crop(image, box, factor))
    result = []
    for line in data.splitlines()[1:]:
        cols = line.split("\t")
        if len(cols) != 12 or not cols[11].strip():
            continue
        x, y, w, h = map(int, cols[6:10])
        result.append((cols[11].strip(), box[0] + x // factor,
                       box[1] + (y + h // 2) // factor))
    return result


def digit(image, box):
    data = command("magick", "png:-", "-colorspace", "gray", "-negate", "png:-",
                   input=crop(image, box, 6))
    return read_image_text(image, "--psm", "10", "-c",
                           "tessedit_char_whitelist=0123456789", crop=data).strip()


def pixels(image, box):
    x, y, width, height = box
    data = command(
        "magick",
        str(image),
        "-crop",
        f"{width}x{height}+{x}+{y}",
        "+repage",
        "-alpha",
        "off",
        "-depth",
        "8",
        "rgb:-",
    )
    return list(zip(data[0::3], data[1::3], data[2::3]))


def favicon_left(image, row):
    # The central band excludes the row border; the indent guide is dimmer
    # than the globe. OCR locates the row, not the horizontal indent.
    x, y = row
    width = x - 5
    data = pixels(image, (0, y - 5, width, 11))
    columns = [sum(max(data[i * width + j]) >= 110 for i in range(11))
               for j in range(width)]
    left = next((j for j, count in enumerate(columns) if count >= 3), None)
    require(left is not None, f"favicon not found before title at {row}")
    return left


def panel_button(image, color):
    # Panel icons have distinct colors. Locate the icon in the nav strip,
    # independently of the height of the toolbar and the count badge.
    width = GRID_INSET + 2 * (NAV_BUTTON + GRID_GAP)
    points = [(i % width, i // width)
              for i, rgb in enumerate(pixels(image, (0, 0, width, NAV_HEIGHT)))
              if rgb == color]
    require(points, f"panel icon {color} not found in {image.name}")
    xs, ys = zip(*points)
    return (min(xs) + max(xs)) // 2, (min(ys) + max(ys)) // 2


class Check:
    def __init__(self, seat, base):
        self.seat = seat
        self.base = base
        self.n = 0
        self.observations = []

    def snap(self, label):
        self.n += 1
        return self.seat.screenshot(f"{self.n:02d}-{label}")

    def observe(self, image, **values):
        self.observations.append({"image": image.name, **values})

    def rows(self, image):
        left, width = TITLE_COLUMN
        # At 3x, OCR joins a parent's fold arrow to its title.
        entries = words(image, (left, NAV_HEIGHT, width, 720 - NAV_HEIGHT), factor=2)
        rows = {word: (x, y) for word, x, y in entries if word in TITLES and x < 120}
        self.observe(image, sidebar_words=entries, rows=rows)
        return rows

    def wait(self, label, predicate, timeout=10):
        deadline = time.monotonic() + timeout
        while True:
            image = self.snap(label)
            value = predicate(image)
            if value is not None:
                return image, value
            if time.monotonic() >= deadline:
                raise AssertionError(f"{label}: expected visual state not found; see {image.name}")
            time.sleep(0.35)

    def expect_rows(self, *titles, label="rows"):
        time.sleep(0.25)

        def match(image):
            rows = self.rows(image)
            order = tuple(sorted(rows, key=lambda title: rows[title][1]))
            return rows if order == titles else None
        return self.wait(label, match)

    def page(self, title):
        def match(image):
            text = words(image, (SIDEBAR, 45, 1020, 300), factor=1)
            self.observe(image, page_words=text)
            headings = [y for word, _, y in text if word == title.upper()]
            return True if any(word == "PAGE" and abs(y - heading) <= 5
                               for heading in headings for word, _, y in text) else None
        self.wait(f"active-{title}", match)

    def navigate(self, title):
        self.seat.key("l", ("ctrl",))
        self.seat.key("a", ("ctrl",))
        self.seat.type(f"{self.base}/sidebar-{title.lower()}.html")
        self.seat.key("Return")
        self.page(title)

    def start(self, title="Atlas"):
        time.sleep(2)
        self.navigate(title)
        self.expect_rows(title)

    def add(self, title):
        self.seat.key("t", ("ctrl",))
        self.navigate(title)

    def select(self, title, rows):
        self.seat.click(135, rows[title][1])
        self.page(title)

    def child(self, parent, title, rows):
        self.select(parent, rows)
        # The '+' bar follows the final visible row with the same pitch.
        self.seat.click(125, max(y for _, y in rows.values()) + PITCH, button="middle")
        self.navigate(title)

    def fold(self, parent, rows):
        x, y = rows[parent]
        self.seat.click(x - 16, y)
        self.seat.move(*PARK)

    def indent(self, image, rows, child, parent, expected):
        child_x = favicon_left(image, rows[child])
        parent_x = favicon_left(image, rows[parent])
        actual = child_x - parent_x
        self.observe(image, indent={"child": child, "parent": parent,
                                    "actual": actual, "expected": expected})
        require(abs(actual - expected) <= 2,
                f"{child} relative to {parent}: favicon offset {actual}px, expected {expected}px")

    def count(self, image, color):
        nav = (0, SIDEBAR_TOP, SIDEBAR, NAV_HEIGHT)
        slots = 5 if REDDIT in pixels(image, nav) else 4
        box = panel_nav_count_box(int(color == REDDIT), slots)
        value = digit(image, box)
        self.observe(image, count_box=box, nav_count=value)
        return value

    def drag(self, title, rows, destination):
        """Observe the reflow from the drag-only pinned placeholder before dropping."""
        y = rows[title][1]
        self.seat.move(140, y)
        self.seat._pointer("down left")
        try:
            self.seat.move(190, y)
            time.sleep(0.4)
            # Move the newly laid-out preview outside the OCR crop.
            self.seat.move(*PARK)
            time.sleep(0.15)
            image = self.snap("drag-layout")
            x, y = destination(image, self.rows(image))
            self.observe(image, drag_destination=(x, y))
            self.seat.move(x, y)
            time.sleep(0.25)
            self.snap("drag-target")
        finally:
            self.seat._pointer("up left")
        self.seat.move(*PARK)

    def close_warning(self, first, second=None):
        def match(image):
            entries = words(image, (0, NAV_HEIGHT, SIDEBAR, 100))
            self.observe(image, warning_words=entries)
            for word, x, y in entries:
                if word != first:
                    continue
                if second is None or any(other == second and abs(oy - y) <= 4
                                         for other, _, oy in entries):
                    return x + 6, y
            return None
        _, point = self.wait(f"warning-{first.lower()}", match)
        self.seat.click(*point)
        self.seat.move(*PARK)

    def panel_setup(self):
        self.select_empty_reddit()
        self.add("Ember")
        image, _ = self.expect_rows("Ember")
        self.seat.click(*panel_button(image, TABS))
        self.expect_rows("Atlas")

    def select_empty_reddit(self):
        self.start()
        # With only Tabs populated, the adjacent button opens hidden panels.
        self.seat.click(*HIDDEN_PANELS_BUTTON)

        def find_menu(image):
            entries = words(image, (0, NAV_HEIGHT, SIDEBAR, 180))
            self.observe(image, menu_words=entries)
            return next(((x + 10, y) for word, x, y in entries if word == "Reddit"), None)

        _, point = self.wait("hidden-panels", find_menu)
        self.seat.click(*point)
        image, _ = self.expect_rows(label="empty-panel-selected")
        nav = (0, SIDEBAR_TOP, SIDEBAR, NAV_HEIGHT)
        require(REDDIT not in pixels(image, nav), "empty selected panel remained in the nav")


def ctrl_t(c):
    c.start()
    c.add("Birch")
    image, rows = c.expect_rows("Atlas", "Birch")
    c.indent(image, rows, "Atlas", "Birch", 0)
    active_fill = (GRID_INSET + 7, SIDEBAR_TOP + (NAV_HEIGHT - NAV_BUTTON) // 2 + 7, 1, 1)
    require(pixels(image, active_fill) == [(68, 68, 68)],
            "active panel does not have the reference's lighter fill")


def middle_link(c):
    c.start("Birch")
    c.add("Atlas")
    _, rows = c.expect_rows("Birch", "Atlas")
    c.child("Atlas", "Cedar", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    c.select("Atlas", rows)
    image = c.snap("opener-link")
    link = next(((x + 10, y) for word, x, y in words(image, (SIDEBAR, 45, 1020, 300), 1)
                 if word == "OPEN"), None)
    require(link, "OPEN DELTA link not found")
    c.seat.click(*link, button="middle")
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", "Delta")
    c.indent(image, rows, "Delta", "Atlas", 10)
    c.page("Atlas")


def middle_plus(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    image, rows = c.expect_rows("Atlas", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    c.page("Cedar")


def folding(c):
    c.start("Birch")
    c.add("Atlas")
    _, rows = c.expect_rows("Birch", "Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Birch", "Atlas", "Cedar")
    c.child("Cedar", "Delta", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", "Delta")
    c.indent(image, rows, "Delta", "Cedar", 10)

    def expect_count(image, row, expected):
        x, y = row
        value = digit(image, (x - 14, y + 4, 12, 12))
        c.observe(image, descendant_count=value)
        require(value == str(expected), f"expected {expected} folded descendants, saw {value!r}")

    c.fold("Cedar", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", label="child-folded")
    expect_count(image, rows["Cedar"], 1)
    c.fold("Atlas", rows)
    image, rows = c.expect_rows("Birch", "Atlas", label="parent-folded")
    expect_count(image, rows["Atlas"], 2)
    c.fold("Atlas", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", label="child-still-folded")
    expect_count(image, rows["Cedar"], 1)
    c.fold("Cedar", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", "Delta", label="unfolded")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    c.indent(image, rows, "Delta", "Cedar", 10)


def dragging(c):
    c.start("Birch")
    c.add("Atlas")
    c.add("Cedar")
    _, rows = c.expect_rows("Birch", "Atlas", "Cedar")
    c.drag("Cedar", rows, lambda _, r: (140, r["Atlas"][1]))
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", label="nested")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    # The lower quarter of Cedar is the drop slot below Atlas's branch.
    c.drag("Cedar", rows, lambda _, r: (100, r["Cedar"][1] + 11))
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar", label="outdented")
    c.indent(image, rows, "Cedar", "Atlas", 0)
    c.drag("Birch", rows, lambda _, r: (140, r["Cedar"][1] + 11))
    image, rows = c.expect_rows("Atlas", "Cedar", "Birch", label="reordered")
    c.indent(image, rows, "Birch", "Atlas", 0)


def move_panel(c):
    c.panel_setup()
    c.add("Cedar")
    c.add("Maple")
    before, rows = c.expect_rows("Atlas", "Cedar", "Maple")
    require(c.count(before, REDDIT) == "1", "target panel count before move is not 1")
    c.drag("Cedar", rows, lambda image, _: panel_button(image, REDDIT))
    after, _ = c.expect_rows("Atlas", "Maple", label="source-after-move")
    count = c.count(after, REDDIT)
    c.seat.click(*panel_button(after, REDDIT))
    if count != "2":
        time.sleep(0.25)
        c.rows(c.snap("destination-count-failure"))
    require(count == "2", f"target panel count did not increment to 2 (got {count!r})")
    c.expect_rows("Ember", "Cedar", label="destination-after-move")


def address_in_empty_panel(c):
    """An empty panel still shows the previous tab's page; an address typed
    there opens a tab in the shown panel instead of replacing that page."""
    c.select_empty_reddit()
    c.navigate("Ember")
    image, _ = c.expect_rows("Ember", label="reddit-after-address")
    c.seat.click(*panel_button(image, TABS))
    c.expect_rows("Atlas", label="tabs-unchanged")
    c.page("Atlas")


def pin(c):
    c.panel_setup()
    c.add("Maple")
    before, rows = c.expect_rows("Atlas", "Maple")
    old_y = rows["Atlas"][1]
    c.drag("Maple", rows, lambda *_: (GRID_INSET + PINNED_SIZE // 2,
                                     TAB_LIST_TOP + PINNED_SIZE // 2))
    image, rows = c.expect_rows("Atlas", label="pinned")
    shift = PINNED_SIZE + GRID_GAP
    require(abs(rows["Atlas"][1] - old_y - shift) <= 2,
            "remaining tab did not move beneath the pinned grid")
    tile = (GRID_INSET, TAB_LIST_TOP, PINNED_SIZE, PINNED_SIZE)
    def expect_maple_tile(image):
        magenta = sum(r > 200 and g < 60 and b > 150 for r, g, b in pixels(image, tile))
        c.observe(image, pinned_tile=tile, magenta_pixels=magenta)
        require(magenta >= 150, f"Maple favicon not visible in pinned tile: {magenta} magenta pixels")

    expect_maple_tile(image)
    c.select("Atlas", rows)
    image = c.snap("inactive-pinned")
    stripe_pixels = pixels(image, (tile[0], tile[1] + PINNED_SIZE - 4, PINNED_SIZE, 4))
    require(stripe_pixels.count(TABS) >= 30, "pinned tab lacks its panel colour underline")
    require(pixels(image, (tile[0] + 2, tile[1] + 2, 1, 1)) == [(40, 40, 40)],
            "inactive pinned tab has a visible tile background")
    center = (tile[0] + PINNED_SIZE // 2, tile[1] + PINNED_SIZE // 2)
    c.seat.click(*center)
    c.page("Maple")
    c.seat.click(*panel_button(image, REDDIT))
    image, _ = c.expect_rows("Ember", label="shared-pin")
    c.page("Ember")
    expect_maple_tile(image)
    c.seat.click(*panel_button(image, TABS))
    _, rows = c.expect_rows("Atlas")
    c.seat.drag(center, (140, rows["Atlas"][1] + 11))
    c.seat.move(*PARK)
    image, rows = c.expect_rows("Atlas", "Maple", label="unpinned")
    require(abs(rows["Atlas"][1] - old_y) <= 2, "empty pinned grid still occupies space")
    c.indent(image, rows, "Maple", "Atlas", 0)
    c.select("Maple", rows)


def wheel(c):
    c.panel_setup()
    _, nav_y = panel_button(c.snap("nav"), TABS)
    c.seat.move(110, nav_y)
    c.seat.scroll(1)
    c.expect_rows("Ember", label="wheel-next")
    c.page("Ember")
    c.seat.move(110, nav_y)
    c.seat.scroll(-1)
    c.expect_rows("Atlas", label="wheel-previous")
    c.page("Atlas")


def close_parents(c):
    c.start("Birch")
    c.add("Atlas")
    _, rows = c.expect_rows("Birch", "Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Birch", "Atlas", "Cedar")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Birch", "Atlas")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.seat.move(*PARK)
    c.close_warning("Close", "tabs")
    image, _ = c.expect_rows("Birch", label="folded-branch-closed")
    require(c.count(image, TABS) == "1", "folded child remains in panel count")
    c.add("Atlas")
    _, rows = c.expect_rows("Birch", "Atlas")
    c.child("Atlas", "Cedar", rows)
    image, rows = c.expect_rows("Birch", "Atlas", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.seat.move(*PARK)
    image, rows = c.expect_rows("Birch", "Cedar", label="unfolded-parent-closed")
    c.indent(image, rows, "Birch", "Cedar", 0)


def close_last_branch(c):
    c.start("Atlas")
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    image, rows = c.expect_rows("Atlas", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", 10)

    def close_atlas_branch(rows):
        y = rows["Atlas"][1]
        c.seat.move(135, y)
        time.sleep(0.3)
        c.seat.click(SIDEBAR - 17, y, button="right")
        c.seat.move(*PARK)

    close_atlas_branch(rows)
    image, rows = c.expect_rows("Atlas", "Cedar", label="last-branch-retained")
    c.indent(image, rows, "Cedar", "Atlas", 10)
    c.page("Cedar")
    # The same gesture must close the branch once another root can survive it.
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    close_atlas_branch(rows)
    c.expect_rows("Birch", label="branch-closed-with-sibling")
    c.page("Birch")


def close_button(c):
    c.start()
    c.add("Cedar")
    c.seat.move(*PARK)
    image, rows = c.expect_rows("Atlas", "Cedar", label="not-hovered")
    y = rows["Cedar"][1]
    box = (SIDEBAR - 22, y - 9, 18, 18)
    def bright(img):
        return sum(min(rgb) >= 140 for rgb in pixels(img, box))
    before = bright(image)
    c.seat.move(135, y)
    def visible(img):
        count = bright(img)
        c.observe(img, close_icon_pixels=count, before_hover=before)
        return count if count >= before + 10 else None
    c.wait("close-icon-visible", visible)
    c.seat.click(SIDEBAR - 17, y)
    c.seat.move(*PARK)
    _, rows = c.expect_rows("Atlas", label="close-button-closed")
    c.seat.move(135, rows["Atlas"][1])
    time.sleep(0.3)
    c.seat.click(SIDEBAR - 17, rows["Atlas"][1])
    c.seat.move(*PARK)
    c.expect_rows("Atlas", label="last-tab-survives-click")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.seat.move(*PARK)
    image, _ = c.expect_rows("Atlas", label="last-tab-survives-middle")
    require(c.count(image, TABS) == "1", "last tab count changed")
    c.page("Atlas")


CASES = [ctrl_t, middle_link, middle_plus, folding, dragging, move_panel,
         address_in_empty_panel, pin,
         wheel, close_parents, close_button, close_last_branch]


def run_case(case, binary, base, out, prefs=""):
    out.mkdir(parents=True)
    if case is wheel:
        prefs += '"sidebar.wheel_switches_panels" = true\n'
    if prefs:
        profile = out / "config" / "browser"
        profile.mkdir(parents=True)
        (profile / "prefs.toml").write_text(prefs)
    result = {"step": case.__name__, "ok": False, "evidence": str(out)}
    try:
        with Seat([binary], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0) as seat:
            check = Check(seat, base)
            try:
                seat.wait_for_window("browser")
                case(check)
                require(seat.window_ids("browser"), "no browser window at the end of the case")
                result["ok"] = True
            except Exception as error:
                result["error"] = str(error)
                try:
                    check.snap("FAIL")
                except Exception as screenshot_error:
                    result["screenshot_error"] = str(screenshot_error)
            finally:
                (out / "observations.json").write_text(json.dumps(check.observations, indent=2))
    except Exception as error:
        result.update(ok=False, error=str(error))
    print(("PASS " if result["ok"] else "FAIL ") + case.__name__ +
          (f": {result['error']}" if "error" in result else ""), flush=True)
    return result


def main(cases=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(TARGET / "debug/browser"))
    parser.add_argument("--case", action="append", help="Run only the named case (repeatable)")
    args = parser.parse_args()
    cases = cases or [(case, "") for case in CASES]
    if args.case:
        cases = [(case, prefs) for case, prefs in cases if case.__name__ in args.case]
        if len(cases) != len(set(args.case)):
            parser.error("unknown case")
    args.out.mkdir(parents=True, exist_ok=False)
    out = args.out.resolve()
    server = serve_fixtures()
    try:
        base = f"http://127.0.0.1:{server.server_address[1]}"
        results = [run_case(case, args.binary, base, out / f"{i:02d}-{case.__name__}", prefs)
                   for i, (case, prefs) in enumerate(cases, 1)]
    finally:
        server.shutdown()
        server.server_close()
    (out / "results.json").write_text(json.dumps(results, indent=2))
    passed = sum(result["ok"] for result in results)
    print(f"{passed}/{len(results)} passed", flush=True)
    raise SystemExit(0 if passed == len(results) else 1)


if __name__ == "__main__":
    main()
