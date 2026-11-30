"""Exercise the Sidebery sidebar using a private scale-1 Wayland seat.

Build: cargo build --release --bins && cargo build --bins --examples
Run: python scripts/sidebar_check.py OUT_DIR [--binary PATH]
Each numbered case starts with fresh browser data and preserves screenshots,
OCR observations and app.log. No external pages or host input are needed.
"""

import argparse
import json
import subprocess
import time
from pathlib import Path

from seat import Seat, serve_fixtures

ROOT = Path(__file__).resolve().parent.parent
TITLES = {"Atlas", "Birch", "Cedar", "Delta", "Ember", "Maple"}
SIDEBAR = 260
ROW = 30
PITCH = 32
NAV_Y = 17
TABS = (17, NAV_Y)
OTHER_PANEL = (49, NAV_Y)
PARK = (850, 600)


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


def words(image, box, factor=3, psm=11):
    data = command("tesseract", "stdin", "stdout", "--psm", str(psm), "tsv",
                   input=crop(image, box, factor)).decode()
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
    return command("tesseract", "stdin", "stdout", "--psm", "10", "-c",
                   "tessedit_char_whitelist=0123456789", input=data).decode().strip()


def pixels(image, box):
    data = command("magick", "png:-", "-alpha", "off", "-depth", "8", "rgb:-",
                   input=crop(image, box))
    return list(zip(data[0::3], data[1::3], data[2::3]))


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
        entries = words(image, (0, 34, SIDEBAR, 680))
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

    def indent(self, rows, child, parent, expected):
        actual = rows[child][0] - rows[parent][0]
        require(abs(actual - expected) <= 2,
                f"{child} relative to {parent}: title offset {actual}px, expected {expected}px")

    def count(self, image, button):
        value = digit(image, (button[0] + 2, 1, 13, 13))
        self.observe(image, button=button, nav_count=value)
        return value

    def drag(self, title, rows, destination):
        """Observe the reflow from the drag-only pinned placeholder before dropping."""
        y = rows[title][1]
        self.seat.move(140, y)
        self.seat._pointer("down left")
        try:
            self.seat.move(190, y)
            time.sleep(0.4)
            image = self.snap("drag-layout")
            x, y = destination(image, self.rows(image))
            self.seat.move(x, y)
            time.sleep(0.25)
            self.snap("drag-target")
        finally:
            self.seat._pointer("up left")
        self.seat.move(*PARK)

    def panel_setup(self):
        self.start()
        # With only Tabs populated, the adjacent button opens hidden panels.
        self.seat.click(*OTHER_PANEL)

        def find_menu(image):
            entries = words(image, (0, 34, SIDEBAR, 150))
            self.observe(image, menu_words=entries)
            # Choose Globalcomix, which has no external home-page button.
            return next(((x + 15, y) for word, x, y in entries if word == "Globalcomix"), None)

        _, point = self.wait("hidden-panels", find_menu)
        self.seat.click(*point)
        image, _ = self.expect_rows(label="empty-panel-selected")
        require(self.count(image, OTHER_PANEL) == "0", "target panel was not selected empty")
        self.add("Ember")
        self.expect_rows("Ember")
        self.seat.click(*TABS)
        self.expect_rows("Atlas")


def ctrl_t(c):
    c.start()
    c.add("Birch")
    _, rows = c.expect_rows("Birch", "Atlas")
    c.indent(rows, "Birch", "Atlas", 0)


def middle_link(c):
    c.start("Birch")
    c.add("Cedar")
    c.add("Atlas")
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    # Set up a nonempty opener branch while Atlas remains the active page.
    c.drag("Cedar", rows, lambda _, r: (140, r["Atlas"][1]))
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    c.indent(rows, "Cedar", "Atlas", 10)
    c.page("Atlas")
    image = c.snap("opener-link")
    link = next(((x + 10, y) for word, x, y in words(image, (SIDEBAR, 45, 1020, 300), 1)
                 if word == "OPEN"), None)
    require(link, "OPEN DELTA link not found")
    c.seat.click(*link, button="middle")
    _, rows = c.expect_rows("Atlas", "Cedar", "Delta", "Birch")
    c.indent(rows, "Delta", "Atlas", 0)
    c.page("Atlas")


def middle_plus(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar")
    c.indent(rows, "Cedar", "Atlas", 10)
    c.page("Cedar")


def folding(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar")
    c.fold("Atlas", rows)
    image, rows = c.expect_rows("Atlas", label="folded")
    x, y = rows["Atlas"]
    value = digit(image, (x - 14, y + 4, 12, 12))
    c.observe(image, child_count=value)
    require(value == "1", f"folded child count OCR was {value!r}")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Atlas", "Cedar", label="unfolded")
    c.indent(rows, "Cedar", "Atlas", 10)


def dragging(c):
    c.start("Birch")
    c.add("Atlas")
    c.add("Cedar")
    _, rows = c.expect_rows("Cedar", "Atlas", "Birch")
    c.drag("Cedar", rows, lambda _, r: (140, r["Atlas"][1]))
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch", label="nested")
    c.indent(rows, "Cedar", "Atlas", 10)
    # The lower quarter of Cedar is the drop slot below Atlas's branch.
    c.drag("Cedar", rows, lambda _, r: (100, r["Cedar"][1] + 11))
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch", label="outdented")
    c.indent(rows, "Cedar", "Atlas", 0)
    c.drag("Birch", rows, lambda _, r: (140, r["Atlas"][1] - 12))
    _, rows = c.expect_rows("Birch", "Atlas", "Cedar", label="reordered")
    c.indent(rows, "Birch", "Atlas", 0)


def move_panel(c):
    c.panel_setup()
    c.add("Cedar")
    c.add("Maple")
    before, rows = c.expect_rows("Maple", "Cedar", "Atlas")
    require(c.count(before, OTHER_PANEL) == "1", "target panel count before move is not 1")
    c.drag("Cedar", rows, lambda _, r: OTHER_PANEL)
    after, _ = c.expect_rows("Maple", "Atlas", label="source-after-move")
    require(c.count(after, OTHER_PANEL) == "2", "target panel count did not increment to 2")
    c.seat.click(*OTHER_PANEL)
    c.expect_rows("Ember", "Cedar", label="destination-after-move")


def pin(c):
    c.start()
    c.add("Maple")
    before, rows = c.expect_rows("Maple", "Atlas")
    old_y = rows["Atlas"][1]
    c.drag("Maple", rows, lambda _, r: (17, r["Maple"][1] - PITCH))
    image, rows = c.expect_rows("Atlas", label="pinned")
    require(abs(rows["Atlas"][1] - old_y) <= 2,
            "remaining tab did not move beneath a 30px pinned tile (32px pitch)")
    tile = (2, rows["Atlas"][1] - PITCH - 15, 30, 30)
    magenta = sum(r > 200 and g < 60 and b > 150 for r, g, b in pixels(image, tile))
    c.observe(image, pinned_tile=tile, magenta_pixels=magenta)
    require(magenta >= 150, f"Maple favicon not visible in pinned tile: {magenta} magenta pixels")
    c.page("Maple")


def wheel(c):
    c.panel_setup()
    c.seat.move(110, NAV_Y)
    c.seat.scroll(1)
    c.expect_rows("Ember", label="wheel-next")
    c.page("Ember")
    c.seat.move(110, NAV_Y)
    c.seat.scroll(-1)
    c.expect_rows("Atlas", label="wheel-previous")
    c.page("Atlas")


def close_parents(c):
    c.start("Birch")
    c.add("Atlas")
    _, rows = c.expect_rows("Atlas", "Birch")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    # Keep an unrelated, newly loaded tab active while deleting the branch.
    c.add("Ember")
    _, rows = c.expect_rows("Ember", "Atlas", "Cedar", "Birch")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Ember", "Atlas", "Birch")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    image, _ = c.expect_rows("Ember", "Birch", label="folded-branch-closed")
    require(c.count(image, TABS) == "2", "folded child remains in panel count")
    c.add("Atlas")
    _, rows = c.expect_rows("Atlas", "Ember", "Birch")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar", "Ember", "Birch")
    c.indent(rows, "Cedar", "Atlas", 10)
    c.add("Maple")
    _, rows = c.expect_rows("Maple", "Atlas", "Cedar", "Ember", "Birch")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    _, rows = c.expect_rows("Maple", "Cedar", "Ember", "Birch", label="unfolded-parent-closed")
    c.indent(rows, "Cedar", "Birch", 0)


def close_button(c):
    c.start("Cedar")
    c.add("Atlas")
    c.seat.move(*PARK)
    image, rows = c.expect_rows("Atlas", "Cedar", label="not-hovered")
    y = rows["Cedar"][1]
    box = (238, y - 9, 18, 18)
    def bright(img):
        return sum(min(rgb) >= 140 for rgb in pixels(img, box))
    before = bright(image)
    c.seat.move(135, y)
    def visible(img):
        count = bright(img)
        c.observe(img, close_icon_pixels=count, before_hover=before)
        return count if count >= before + 10 else None
    c.wait("close-icon-visible", visible)
    c.seat.click(243, y)
    _, rows = c.expect_rows("Atlas", label="close-button-closed")
    c.seat.move(135, rows["Atlas"][1])
    time.sleep(0.3)
    c.seat.click(243, rows["Atlas"][1])
    c.expect_rows("Atlas", label="last-tab-survives-click")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    image, _ = c.expect_rows("Atlas", label="last-tab-survives-middle")
    require(c.count(image, TABS) == "1", "last tab count changed")
    c.page("Atlas")


CASES = [ctrl_t, middle_link, middle_plus, folding, dragging, move_panel, pin,
         wheel, close_parents, close_button]


def run_case(case, binary, base, out):
    out.mkdir(parents=True)
    result = {"step": case.__name__, "ok": False, "evidence": str(out)}
    try:
        with Seat([binary], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0) as seat:
            check = Check(seat, base)
            try:
                case(check)
                require(seat.alive(), "seat exited")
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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    out = args.out.resolve()
    server = serve_fixtures()
    try:
        base = f"http://127.0.0.1:{server.server_address[1]}"
        results = [run_case(case, args.binary, base, out / f"{i:02d}-{case.__name__}")
                   for i, case in enumerate(CASES, 1)]
    finally:
        server.shutdown()
        server.server_close()
    (out / "results.json").write_text(json.dumps(results, indent=2))
    passed = sum(result["ok"] for result in results)
    print(f"{passed}/{len(results)} passed", flush=True)
    raise SystemExit(0 if passed == len(results) else 1)


if __name__ == "__main__":
    main()
