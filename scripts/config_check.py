"""Check about:config and preference persistence in a private headless seat.

Build: cargo build --bins --examples
Run:   python scripts/config_check.py OUT_DIR [--binary PATH]

OUT_DIR must be empty. Both browser launches use its isolated config/data.
The screenshots use the seat's scale-1, 1280x720 layout.
"""

import argparse
import io
import json
import re
import subprocess
import time
import tomllib
from pathlib import Path

from PIL import Image, ImageOps
from layout import (
    SETTINGS_BUTTON, FIRST_TAB_ROW, CONFIG_FILTER, CONFIG_ROW_ACTION,
    CONFIG_GOOGLE_CHOICE, CONFIG_VALUE_EDIT, PAGE_MIDDLE, ADDRESS_REGION,
    ADDRESS_CLICK, SEARCH_ROW, TAB_LIST_REGION, PAGE_X, PAGE_Y, PAGE_BORDER,
    CONFIG_NAME_ROWS, CONFIG_VALUE_REGION, CONFIG_ERROR_REGION,
    PROBE_MARKER_START, PROBE_MARKER_END,
)
from seat import Seat, TARGET, serve_fixtures
from tab_menu_check import Probe, text_positions
from layout import SCREEN_WIDTH, SCREEN_HEIGHT, seat_px

UTILITY_SURFACE = (PAGE_X, PAGE_Y, SCREEN_WIDTH - PAGE_X, SCREEN_HEIGHT - PAGE_Y)
TOOLBAR_CONTROLS = (PAGE_X, PAGE_Y, SCREEN_WIDTH - PAGE_X, seat_px(106))
TRACKING = "privacy.tracking_prevention"
ENGINE = "search.default_engine"
SUGGESTIONS = "history.suggestions"
ITP_TRUE = "[true]"
ITP_FALSE = "[false]"
QUERY = "configcheck"
SEARCH_URL = f"https://www.google.com/search?q={QUERY}"


def navigate(seat, text):
    seat.key("l", ("ctrl",))
    seat.type(text)
    seat.key("Return")


def filter_rows(seat, name):
    seat.click(*CONFIG_FILTER)
    seat.key("a", ("ctrl",))
    seat.type(name)
    seat.move(*PAGE_MIDDLE)


def region_text(image, box, psm=6):
    with Image.open(image) as screen:
        crop = ImageOps.autocontrast(screen.crop(box).convert("L"))
    crop = crop.resize((crop.width * 2, crop.height * 2))
    data = io.BytesIO()
    crop.save(data, format="PNG")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", str(psm)],
        input=data.getvalue(),
        capture_output=True,
        check=True,
        timeout=15,
    )
    return result.stdout.decode().lower().strip()


def row_text(image):
    return region_text(image, CONFIG_NAME_ROWS)


def address_text(image):
    return region_text(image, ADDRESS_REGION, psm=7)


def prefs_path(seat):
    return seat.out / "config/browser/prefs.toml"


def prefs(seat):
    path = prefs_path(seat)
    return tomllib.loads(path.read_text()) if path.exists() else {}


def file_snapshot(path):
    if not path.exists():
        return None
    stat = path.stat()
    return path.read_bytes(), stat.st_ino, stat.st_mtime_ns


def log_text(seat):
    return (seat.out / "app.log").read_text(errors="replace")


def itp_states(seat):
    return re.findall(r"webkit ITP enabled: (\[[^\n]+\])", log_text(seat))


def ready(seat, image, *, expected_tab="new tab"):
    tabs = region_text(image, TAB_LIST_REGION)
    return expected_tab in tabs and bool(itp_states(seat)), tabs


def web_position(seat, image):
    # input.html has an opaque white background and a fixed 80px #c33 marker.
    # Check the two page edges, not only the presence of the fixture's text.
    with Image.open(image) as screen:
        screen = screen.convert("RGB")
        # Sample the straight edges beyond the rounded top-left corner.
        edge_offset = 20
        outside_border = PAGE_BORDER + 1
        points = [(PAGE_X + edge_offset, PAGE_Y),
                  (PAGE_X - outside_border, PAGE_Y + edge_offset),
                  (PAGE_X + edge_offset, PAGE_Y - outside_border),
                  PROBE_MARKER_START, PROBE_MARKER_END]
        colors = [screen.getpixel(point) for point in points]
    text = seat.text(image).lower()
    white, left, top, red_start, red_end = colors
    ok = (
        "linktarget" in text
        and white == (255, 255, 255)
        and max(left) < 100
        and max(top) < 100
        and red_start == red_end == (204, 51, 51)
    )
    return ok, f"pixels {list(zip(points, colors))}\n{text}"


def config_tab(seat, image):
    address = address_text(image)
    tabs = region_text(image, TAB_LIST_REGION)
    return (
        "about:config" in address and "about:config" in tabs and "input probe" in tabs,
        f"address: {address}\ntabs: {tabs}",
    )


def config_covers_web(seat, image):
    text = seat.text(image).lower()
    with Image.open(image) as screen:
        colors = screen.convert("RGB").getcolors(screen.width * screen.height)
    marker_pixels = sum(count for count, color in colors if color == (204, 51, 51))
    names = re.findall(r"^[a-z]\w*(?:\.\w+)+$", row_text(image), re.M)
    ok = (
        "preference name" in text
        and bool(names)
        and "linktarget" not in text
        and "scrolly" not in text
        and marker_pixels == 0
    )
    return ok, f"web marker pixels: {marker_pixels}; preferences: {names}\n{text}"


def filtered(image, name, value=None):
    text = row_text(image)
    actual_value = region_text(image, CONFIG_VALUE_REGION, psm=7)
    other_names = (
        TRACKING,
        ENGINE,
        SUGGESTIONS,
        "history.enabled",
        "sidebar.hide_empty_panels",
        "sidebar.wheel_switches_panels",
        "tabs.remove_children",
        "tabs.move_new_tab",
        "tabs.move_new_tab_parent",
    )
    ok = (
        name in text
        and all(other not in text for other in other_names if other != name)
        and (value is None or actual_value == value)
    )
    return ok, f"{text}\nvalue: {actual_value}"


def saved(seat, expected):
    actual = prefs(seat)
    ok = actual == expected and all(
        type(actual[k]) is type(v) for k, v in expected.items()
    )
    return ok, repr(actual)


def submit_invalid(seat):
    seat.click(*CONFIG_ROW_ACTION)
    seat.click(*CONFIG_VALUE_EDIT)
    seat.key("a", ("ctrl",))
    seat.type("21")
    seat.key("Return")
    seat.move(*PAGE_MIDDLE)


def invalid_error(image):
    # Crop the name/description/error column separately from the bright editor.
    text = region_text(image, CONFIG_ERROR_REGION)
    ok = SUGGESTIONS in text and re.search(r"value 21\s*is outside 0\.\.=20", text)
    return bool(ok), text


def select_google(seat):
    seat.click(*CONFIG_ROW_ACTION)
    seat.click(*CONFIG_GOOGLE_CHOICE)
    seat.move(*PAGE_MIDDLE)


def address_shortcut(image, probe):
    # The shortcut opens the URL suggestion. Its larger text excludes the
    # selected address field's highlight, which OCR can read as punctuation.
    suggestion = region_text(image, SEARCH_ROW, psm=7)
    _, label, url = suggestion.partition("go to ")
    return bool(label) and "".join(url.split()) == probe, suggestion


def enter_query(seat):
    # Test the choice through the clickable address bar independently of Ctrl+L.
    seat.click(*ADDRESS_CLICK)
    seat.key("a", ("ctrl",))
    seat.type(QUERY)


def google_suggestion(image):
    # The suggestion contains the exact query and engine without the caret or
    # the bookmark star that can introduce extra OCR characters in the field.
    suggestion = region_text(image, SEARCH_ROW, psm=7)
    return suggestion == f"google search: {QUERY}", suggestion


def google_search(seat, image):
    lines = [
        line
        for line in log_text(seat).splitlines()
        if SEARCH_URL in line and "Uri {" in line
    ]
    address = address_text(image)
    return bool(lines) or SEARCH_URL in address, f"address: {address}\n" + "\n".join(
        lines
    )


def click_label(seat, label, area=UTILITY_SURFACE):
    probe = Probe(seat, None)
    position = probe.wait(f"utility-{label.lower().replace(' ', '-')}",
                          lambda image: next(iter(text_positions(image, label, area)), None))
    seat.click(*position)


def display_contains(seat, image, phrase):
    text = " ".join(seat.text(image).lower().split())
    return phrase.lower() in text, text


def enter_backup_path(seat, path, *, initial=False):
    if initial:
        click_label(seat, "Path to a local JSON file")
    else:
        position = getattr(seat, "backup_path_position")
        seat.click(*position)
    position = seat.out / "utility-path-to-a-local-json-file.png"
    if initial:
        seat.backup_path_position = text_positions(position, "Path to a local JSON file", UTILITY_SURFACE)[0]
    seat.key("a", ("ctrl",))
    seat.type(str(path))


def backup_file_state(path):
    backup = json.loads(path.read_text()) if path.exists() else {}
    expected = {"Settings": {"preferences": {TRACKING: False}}}
    return backup.get("version") == 1 and backup.get("sections") == expected, repr(backup)


def sidebar_frame_color(image):
    with Image.open(image) as screen:
        return screen.convert("RGB").getpixel((seat_px(10), SCREEN_HEIGHT - seat_px(48)))


def restored_style_state(seat, image):
    color = sidebar_frame_color(image)
    expected = {TRACKING: False, "sidebar.style_variables": "--frame-bg: #2a4e68;"}
    return prefs(seat) == expected and color == (42, 78, 104), f"{prefs(seat)}; sidebar={color}"


def default_style_state(seat, image):
    color = sidebar_frame_color(image)
    matches, values = saved(seat, {TRACKING: False})
    return matches and color == (40, 40, 40), f"{values}; sidebar={color}"


class Checks:
    def __init__(self):
        self.results = []

    def check(self, seat, name, observe, action=None, timeout=12):
        image_name = f"{len(self.results) + 1:02d}-{name}"
        deadline = time.monotonic() + timeout
        ok, seen = False, ""
        try:
            if action:
                action()
            while True:
                image = seat.screenshot(image_name)
                ok, seen = observe(image)
                if ok or time.monotonic() >= deadline:
                    break
                time.sleep(0.25)
        except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
            ok, seen = False, f"{type(error).__name__}: {error}"
        if not ok:
            try:
                seat.screenshot(image_name)
            except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                seen += f"\nScreenshot failed: {error}"
        result = {
            "step": name,
            "ok": bool(ok),
            "seen": seen,
            "screenshot": str(seat.out / f"{image_name}.png"),
        }
        self.results.append(result)
        print(f"{'PASS' if ok else 'FAIL'} {name}", flush=True)
        if not ok:
            print(f"  {result['screenshot']}: {seen}", flush=True)

    def open_probe_and_config(self, seat, probe, prefix=""):
        self.check(
            seat,
            prefix + "web-probe-loaded",
            lambda image: web_position(seat, image),
            lambda: navigate(seat, probe),
        )
        self.check(
            seat,
            prefix + "settings-opens-new-config-tab",
            lambda image: config_tab(seat, image),
            lambda: seat.click(*SETTINGS_BUTTON),
        )
        self.check(
            seat,
            prefix + "config-covers-web-surface",
            lambda image: config_covers_web(seat, image),
        )

    def first_launch(self, seat, probe):
        self.check(seat, "initial-browser-ready", lambda image: ready(seat, image))
        self.open_probe_and_config(seat, probe)
        self.check(
            seat,
            "search-filters-rows",
            lambda image: filtered(image, TRACKING, "true"),
            lambda: filter_rows(seat, TRACKING),
        )
        self.check(
            seat,
            "toggle-writes-only-changed-bool",
            lambda image: saved(seat, {TRACKING: False}),
            lambda: seat.click(*CONFIG_ROW_ACTION),
        )

        def live_itp(_):
            states = itp_states(seat)
            return bool(states) and states[0] == ITP_TRUE and states[
                -1
            ] == ITP_FALSE, repr(states)

        self.check(seat, "toggle-disables-itp-in-all-sessions", live_itp)

    def check_local_backup(self, seat):
        self.check(seat, "backup-categories-start-unchecked",
                   lambda image: display_contains(seat, image, "select at least one category"),
                   lambda: open_empty_backup(seat))
        destination = seat.out / "local-export.json"
        self.check(seat, "exports-selected-settings-as-local-json", lambda _: backup_file_state(destination),
                   lambda: export_settings(seat, destination))
        source = seat.out / "selective-input.json"
        backup = {"version": 1, "sections": {
            "Settings": {"preferences": {TRACKING: True}},
            "Styles": {"preferences": {"sidebar.style_variables": "--frame-bg: #2a4e68;"}},
        }}
        source.write_text(json.dumps(backup))
        self.check(seat, "restores-only-selected-style-and-paints-sidebar",
                   lambda image: restored_style_state(seat, image),
                   lambda: restore_styles(seat, source))

    def check_local_storage(self, seat):
        favicon = seat.out / "data/browser/session-icons" / ("1" * 64 + ".png")
        favicon.parent.mkdir(parents=True, exist_ok=True)
        favicon.write_bytes(b"cached icon fixture")
        before = file_snapshot(prefs_path(seat))
        self.check(seat, "inspects-session-favicon-cache",
                   lambda image: display_contains(seat, image, "session favicon cache"),
                   lambda: click_label(seat, "Local storage", TOOLBAR_CONTROLS))
        def cleared(_):
            unchanged = before == file_snapshot(prefs_path(seat))
            webkit = "requested WebKit favicon database clearing" in log_text(seat)
            return not favicon.exists() and unchanged and webkit, f"icon exists={favicon.exists()}; preferences unchanged={unchanged}; WebKit clear={webkit}"

        self.check(seat, "clears-favicons-only-after-confirmation", cleared,
                   lambda: confirm_favicon_clear(seat, favicon))

    def check_styles_reset(self, seat):
        self.check(seat, "style-editor-resets-native-colors",
                   lambda image: default_style_state(seat, image),
                   lambda: reset_sidebar_styles(seat))

    def second_launch(self, seat, probe):
        def restarted_itp(_):
            states = itp_states(seat)
            values = prefs(seat)
            return bool(states) and states[0] == ITP_FALSE and values == {
                TRACKING: False
            }, (
                f"first-launch state is archived; new states: {states!r}; prefs: {values!r}"
            )

        self.check(seat, "restart-starts-with-itp-disabled", restarted_itp)
        self.check(seat, "restarted-browser-ready", lambda image: ready(seat, image, expected_tab="about:config"))
        self.open_probe_and_config(seat, probe, prefix="restarted-")
        self.check(
            seat,
            "restart-displays-saved-bool",
            lambda image: filtered(image, TRACKING, "false"),
            lambda: filter_rows(seat, TRACKING),
        )
        before_reset = prefs(seat)

        def removed_override(_):
            ok, after = saved(seat, {})
            return before_reset == {
                TRACKING: False
            } and ok, f"before: {before_reset!r}; after: {after}"

        self.check(
            seat,
            "reset-removes-override",
            removed_override,
            lambda: seat.click(*CONFIG_ROW_ACTION),
        )
        self.check(
            seat,
            "integer-row-filtered",
            lambda image: filtered(image, SUGGESTIONS, "8"),
            lambda: filter_rows(seat, SUGGESTIONS),
        )
        before = file_snapshot(prefs_path(seat))
        self.check(
            seat,
            "out-of-range-int-shows-inline-error",
            invalid_error,
            lambda: submit_invalid(seat),
        )

        def unchanged(_):
            after = file_snapshot(prefs_path(seat))
            return before == after and prefs(
                seat
            ) == {}, f"before: {before!r}; after: {after!r}"

        self.check(seat, "out-of-range-int-does-not-write", unchanged)
        self.check(
            seat,
            "choice-row-filtered",
            lambda image: filtered(image, ENGINE),
            lambda: filter_rows(seat, ENGINE),
        )
        self.check(
            seat,
            "choice-saves-google",
            lambda image: saved(seat, {ENGINE: "g"}),
            lambda: select_google(seat),
        )
        self.check(
            seat,
            f"switch-to-web-restores-page-at-x{PAGE_X}-y{PAGE_Y}",
            lambda image: web_position(seat, image),
            lambda: seat.click(*FIRST_TAB_ROW),
        )
        self.check(
            seat,
            "ctrl-l-focuses-address-after-tab-switch",
            lambda image: address_shortcut(image, probe),
            lambda: seat.key("l", ("ctrl",)),
            timeout=5,
        )
        self.check(
            seat,
            "plain-query-suggests-google",
            google_suggestion,
            lambda: enter_query(seat),
        )
        self.check(
            seat,
            "plain-query-navigates-to-google",
            lambda image: google_search(seat, image),
            lambda: seat.key("Return"),
            timeout=20,
        )


def open_empty_backup(seat):
    click_label(seat, "Config backup", TOOLBAR_CONTROLS)
    click_label(seat, "Export selected")


def export_settings(seat, destination):
    click_label(seat, "Settings", (PAGE_X, PAGE_Y + seat_px(115), seat_px(640), seat_px(125)))
    click_label(seat, "Export selected")
    enter_backup_path(seat, destination, initial=True)
    click_label(seat, "Save JSON file")


def restore_styles(seat, source):
    enter_backup_path(seat, source)
    click_label(seat, "Open JSON file")
    categories = (PAGE_X, PAGE_Y + seat_px(115), seat_px(640), seat_px(115))
    click_label(seat, "Settings", categories)
    click_label(seat, "Styles", categories)
    click_label(seat, "Restore selected")


def reset_sidebar_styles(seat):
    click_label(seat, "Sidebar styles", TOOLBAR_CONTROLS)
    click_label(seat, "Reset styles")


def confirm_favicon_clear(seat, favicon):
    click_label(seat, "Clear favicon cache")
    if not favicon.exists():
        raise RuntimeError("favicon deleted before confirmation")
    click_label(seat, "Confirm clear favicon cache")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error(
            "OUT_DIR must be empty so the first launch uses default preferences"
        )
    server = serve_fixtures()
    probe = f"http://127.0.0.1:{server.server_address[1]}/input.html"
    checks = Checks()
    options = {"env": {"RUST_LOG": "browser=debug,warn"}, "scale": 1.0}
    try:
        with Seat([str(args.binary.resolve())], out, **options) as seat:
            checks.first_launch(seat, probe)
            checks.check_local_backup(seat)
            checks.check_styles_reset(seat)
            checks.check_local_storage(seat)
        # Seat truncates app.log on launch; preserve the first launch's evidence.
        (out / "app.log").rename(out / "first-launch.log")
        with Seat([str(args.binary.resolve())], out, **options) as seat:
            checks.second_launch(seat, probe)
    finally:
        server.shutdown()
        server.server_close()
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    failed = sum(not result["ok"] for result in checks.results)
    print(f"{len(checks.results) - failed}/{len(checks.results)} passed", flush=True)
    raise SystemExit(1 if failed else 0)


if __name__ == "__main__":
    main()
