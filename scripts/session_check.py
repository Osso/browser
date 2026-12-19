"""Verify browser session restore in a private cage + nested niri seat.

From scripts/: python session_check.py OUT [--case restore|terminate|crash|certificates|perf]
Build first: cargo build --bin browser --example vpointer. Set CARGO_TARGET_DIR only for a custom build directory.
"""

import argparse
import json
import os
import re
import signal
import subprocess
from pathlib import Path
from statistics import median, quantiles
from threading import Thread
import time

from PIL import Image

import seat
import shared_certificates_check as certificates
from containers_check import ORANGE
from layout import (DOCUMENT_CROP, FIRST_PINNED_TILE, MARGIN, PINNED_ROW_SHIFT,
                    SCREEN_HEIGHT, SIDEBAR_WIDTH, STYLE, TAB_LIST_TOP, TAB_PITCH,
                    panel_nav_count_box, panel_nav_slot, tab_row)
from session_store import last_write_ns, read_session, session_files
from sidebar_check import digit, pixels, require, words
from tab_menu_check import (BLUE, CONTAINER_PROFILE, TITLES, DocumentServer,
                            Probe, new_child, text_positions)

TABS = 4_000
STARTUP_LIMIT = 2.0
SCROLL_STEPS = 36
P95_SCROLL_FRAME_MS = 95.0
MAX_SCROLL_FRAME_MS = 200.0
START_MARKER = "session-probe start "
START_WRAPPER = (
    "import os, sys, time; "
    f"print({START_MARKER!r} + str(time.monotonic_ns()), flush=True); "
    "os.execv(sys.argv[1], sys.argv[1:])"
)
PREFS = '[sidebar]\nhide_empty_panels = false\n'
# Four visible panels, Add Panel, and Settings; no hidden panels.
NAV_SLOTS = 6


class SessionProbe(Probe):
    def row_words(self, image):
        left = 29
        width = SIDEBAR_WIDTH - left - 35
        rows = ((left, TAB_LIST_TOP + index * TAB_PITCH, width, TAB_PITCH)
                for index in range(5))
        return [entry for row in rows for entry in words(image, row, psm=7)
                if entry[0] in TITLES]

    def page(self, heading):
        def visible(image):
            entire_page = words(image, DOCUMENT_CROP, factor=2, psm=6)
            text = " ".join(word for word, _, _ in entire_page).lower()
            return text if heading.lower() in text else None

        return self.wait(f"page-{heading.replace(' ', '-').lower()}", visible)


def session_path(profile):
    """The legacy JSON path that fixtures write; the browser imports it into session.sqlite."""
    return profile / "data/browser/session.json"


def profile_env(profile):
    return {f"XDG_{key.upper()}_HOME": str(profile / key) for key in ("data", "config", "cache")}


def window_state(profile):
    return read_session(session_path(profile))["windows"][0]


def wait_until(predicate, message, timeout=8, interval=.04):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(interval)
    raise AssertionError(message)


def close_window(private):
    private.run("niri", "msg", "action", "close-window")
    private.wait_for_app_exit()


def restored_row(index):
    x, y = tab_row(index)
    return x, y + PINNED_ROW_SHIFT


def rename_child(probe):
    probe.context(probe.row("Delta"))
    probe.choose("Edit title")
    probe.seat.type("Grove")
    probe.seat.key("Return")
    TITLES.add("Grove")
    probe.context(probe.row("Grove"))
    probe.submenu("Set color")
    probe.choose("Blue", depth=1)


def create_tree(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.context(probe.row("Birch"))
    probe.submenu("Reopen in")
    before = probe.server.count("Birch")
    probe.choose("Work", depth=1)
    probe.expect_load("Birch", before)
    probe.navigate("Delta")
    probe.session("empty")
    rename_child(probe)
    probe.activate("Atlas")
    _, y = probe.row("Atlas")
    x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAV_MARGIN"] + STYLE["FAVICON"] // 2
    probe.seat.click(x, y)
    probe.rows("Atlas")
    probe.navigate("Cedar", new=True)
    probe.context(probe.row("Cedar"))
    probe.choose("Pin")
    probe.rows("Atlas")


def populate(binary, out, profile, server):
    with seat.Seat([str(binary)], out, env=profile_env(profile), scale=1) as private:
        private.wait_for_window("browser")
        probe = SessionProbe(private, server)
        create_tree(probe)
        private.click(*panel_nav_slot(2, NAV_SLOTS))
        probe.navigate("Spruce", new=True)
        private.click(*panel_nav_slot(1, NAV_SLOTS))
        probe.navigate("Birch", new=True)
        probe.navigate("Amber", new=True)
        probe.rows("Birch", "Amber")
        wait_until(lambda: saved_active_title(profile) == "Amber",
                   "the debounce did not persist the open window")
        before = last_write_ns(session_path(profile))
        private.click(*restored_row(0))
        require(last_write_ns(session_path(profile)) == before,
                "session write did not debounce the tab switch")
        close_window(private)


def saved_active_title(profile):
    try:
        return active_title(window_state(profile))
    except (FileNotFoundError, IndexError, StopIteration):
        return None


def active_title(window):
    tab = next(tab for tab in window["tabs"] if tab["id"] == window["active_tab"])
    return tab["title"]


def verify_saved_file(profile):
    window = window_state(profile)
    by_title = {tab["title"]: tab for tab in window["tabs"]}
    atlas, child = by_title["Atlas"], by_title["Delta"]
    require(active_title(window) == "Birch" and window["active_panel"] == "reddit",
            "normal close did not immediately persist the new active tab and panel")
    require(child["panel"] == "tabs" and child["parent"] == atlas["id"] and atlas["folded"],
            "the session did not save the folded tab tree")
    require(child["container"] == "work" and child["custom_title"] == "Grove"
            and child["color"] and child["history"], "the child lost container, title, color or history")
    require(by_title["Cedar"]["pinned"] and by_title["Cedar"]["favicon_key"],
            "the pinned tab lost its state or cached favicon")
    panels = {panel["id"]: panel["active_tab"] for panel in window["panels"]}
    require(panels["tabs"] == atlas["id"] and panels["reddit"] == by_title["Birch"]["id"]
            and panels["youtube"] == by_title["Spruce"]["id"],
            "the window did not retain the three panels' active tabs")


def counts(server):
    return {title: server.count(title) for title in ("Atlas", "Birch", "Cedar", "Delta", "Amber", "Spruce")}


def assert_initial_sidebar(probe, before):
    probe.page("Birch document")
    probe.rows("Birch", "Amber")
    image = probe.seat.screenshot("restored-panel-counts-and-pin")
    for index, expected in enumerate(("2", "2", "1")):
        require(digit(image, panel_nav_count_box(index, NAV_SLOTS)) == expected,
                f"panel {index} did not show {expected} in its count")
    x, y = FIRST_PINNED_TILE
    icon = pixels(image, (x - 5, y - 5, 11, 11))
    require(any(r > g + 12 and b > g + 12 for r, g, b in icon),
            "pinned row did not paint its cached magenta favicon")
    probe.context(FIRST_PINNED_TILE)
    probe.menu_item("Unpin")
    probe.seat.key("Escape")
    expected = dict(before, Birch=before["Birch"] + 1)
    require(counts(probe.server) == expected, f"unexpected startup requests: {counts(probe.server)}")


def unfold_saved_tree(probe):
    probe.seat.click(*panel_nav_slot(0, NAV_SLOTS))
    probe.rows("Atlas")
    probe.page("Birch document")
    probe.seat.click(*probe.row("Atlas"))
    probe.page("Atlas document")
    x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAV_MARGIN"] + STYLE["FAVICON"] // 2
    probe.seat.click(x, restored_row(0)[1])
    atlas, child = probe.rows("Atlas", "Grove")
    require(child[1] > atlas[1] + 6, "restored child was not indented")
    y = child[2]
    image = probe.seat.screenshot("restored-tree-container-and-color")
    stripe = pixels(image, (SIDEBAR_WIDTH - 9, y - 8, 9, 16))
    # The compositor can round the stripe's color by a few byte values.
    matches = sum(all(abs(channel - wanted) <= 3 for channel, wanted in zip(rgb, ORANGE))
                  for rgb in stripe)
    require(matches >= 6, "restored child did not show the Work container mark")
    area = pixels(image, (0, y - 9, SIDEBAR_WIDTH // 3, 18))
    require(BLUE in area, "restored child did not show its custom color mark")


def restart(binary, out, profile, server, before):
    with seat.Seat([str(binary)], out, env=profile_env(profile), scale=1) as private:
        private.wait_for_window("browser")
        probe = SessionProbe(private, server)
        assert_initial_sidebar(probe, before)
        unfold_saved_tree(probe)
        require(server.count("Delta") == before["Delta"], "unfolding loaded the child")
        probe.seat.click(*probe.row("Grove"))
        probe.page("Delta document")
        probe.session("empty")
        require(server.count("Delta") == before["Delta"] + 1, "activation did not load the child once")
        private.key("Left", ("alt",))
        probe.page("Birch document")
        private.key("Right", ("alt",))
        probe.page("Delta document")
        close_window(private)


def verify_disabled(binary, out, profile, server):
    prefs = profile / "config/browser/prefs.toml"
    prefs.write_text(PREFS + "[session]\nrestore = false\n")
    previous = session_files(session_path(profile))
    before = counts(server)
    with seat.Seat([str(binary)], out, env=profile_env(profile), scale=1) as private:
        private.wait_for_window("browser")
        probe = SessionProbe(private, server)
        box = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 45)
        probe.wait("starts-fresh", lambda image: next(iter(text_positions(image, "New Tab", box)), None))
        close_window(private)
    require(counts(server) == before, "session.restore=false opened a saved document")
    require(session_files(session_path(profile)) == previous, "disabled restore overwrote the session")


def restore_case(binary, out):
    profile = out / "profile"
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(CONTAINER_PROFILE)
    prefs = config / "prefs.toml"
    prefs.write_text(PREFS + "[menu]\ntab_layout = '[\"reopen\",\"pin\",\"duplicate\",\"edit_title\",\"color\"]'\n")
    TITLES.add("Spruce")
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            populate(binary, out / "before", profile, server)
            verify_saved_file(profile)
            before = counts(server)
            prefs.write_text(PREFS)
            restart(binary, out / "after", profile, server, before)
            verify_disabled(binary, out / "disabled", profile, server)
            return {"result": "pass", "before_restart": before, "after_restart": counts(server)}
        finally:
            server.shutdown()


def terminate_case(binary, out):
    profile = out / "profile"

    def browser_windows():
        windows = json.loads(private.run("niri", "msg", "--json", "windows"))
        return [w for w in windows if w["app_id"] == "browser"]

    for phase in ("before", "after"):
        with seat.Seat([str(binary)], out / phase, env=profile_env(profile),
                       renderer="pixman", scale=1) as private:
            private.wait_for_window("browser")
            if phase == "before":
                private.key("n", ("ctrl",))
            wait_until(lambda: len(browser_windows()) == 2, f"missing window {phase} restart")
            os.kill(browser_windows()[0]["pid"], signal.SIGTERM)
            private.wait_for_app_exit()
        require(len(read_session(session_path(profile))["windows"]) == 2,
                "deployment quit did not save both windows")
    return {"result": "pass", "restored_windows": 2}


def kill_browser(private):
    (pid,) = [window["pid"] for window in json.loads(private.run("niri", "msg", "--json", "windows"))
              if window["app_id"] == "browser"]
    os.kill(pid, signal.SIGKILL)
    wait_until(lambda: private._app_exit_status() is not None, "the killed browser did not exit")
    require(private._app_exit_status() != 0, "the killed browser reported a clean exit")


def crash_case(binary, out):
    """An abrupt exit keeps every change that the session debounce already committed."""
    profile = out / "profile"
    (profile / "config/browser").mkdir(parents=True)
    (profile / "config/browser/prefs.toml").write_text(PREFS)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with seat.Seat([str(binary)], out / "before", env=profile_env(profile), scale=1) as private:
                private.wait_for_window("browser")
                probe = SessionProbe(private, server)
                probe.navigate("Atlas")
                probe.navigate("Birch", new=True)
                probe.rows("Atlas", "Birch")
                wait_until(lambda: saved_active_title(profile) == "Birch",
                           "the debounce did not commit the second tab")
                kill_browser(private)
            before = counts(server)
            with seat.Seat([str(binary)], out / "after", env=profile_env(profile), scale=1) as private:
                private.wait_for_window("browser")
                probe = SessionProbe(private, server)
                probe.rows("Atlas", "Birch")
                probe.page("Birch document")
                close_window(private)
            require(counts(server)["Atlas"] == before["Atlas"], "restart loaded the inactive tab")
            return {"result": "pass", "tabs": [tab["title"] for tab in window_state(profile)["tabs"]]}
        finally:
            server.shutdown()


def certificates_case(binary, out):
    profile = out / "profile"
    certificates.prepare(profile, active_url="about:certificates")
    with certificates.start(binary, out, profile) as check:
        certificates.page_text(check, "No saved site certificate exceptions.")
    return {"result": "pass"}


def synthetic_session(profile):
    path = session_path(profile)
    path.parent.mkdir(parents=True, exist_ok=True)
    tabs = [{"id": index, "panel": "tabs", "url": "", "title": f"Batch {index:04d}"}
            for index in range(TABS)]
    window = {"active_panel": "tabs", "active_tab": 0,
              "panels": [{"id": "tabs", "active_tab": 0}], "tabs": tabs}
    path.write_text(json.dumps({"windows": [window]}))


def first_frame(private):
    log_path = private.out / "app.log"

    def launch_stamp():
        return next((int(line.removeprefix(START_MARKER))
                     for line in log_path.read_text(errors="replace").splitlines()
                     if line.startswith(START_MARKER)), None)

    started = wait_until(launch_stamp, "no browser launch timestamp", interval=.005)
    path = private.out / "first-painted-rows.png"
    box = (0, 0, SIDEBAR_WIDTH, 3 * TAB_PITCH)

    def sample():
        capture_top_rows(private, path)
        elapsed = (time.monotonic_ns() - started) / 1e9
        # Do not run OCR while the screen-capture region is still the desktop.
        with Image.open(path) as image:
            extrema = image.getextrema()
        if all(low == high for low, high in extrema):
            return None
        return elapsed if text_positions(path, "Batch", box) else None

    elapsed = wait_until(sample, "no painted synthetic tab rows", interval=.005)
    private.screenshot("initial-4000")
    return elapsed


def capture_top_rows(private, path):
    height = 3 * TAB_PITCH
    private.run("grim", "-g", f"0,{TAB_LIST_TOP} {SIDEBAR_WIDTH}x{height}", str(path))


def read_top_rows(private):
    path = private.out / "scroll-sample.png"
    capture_top_rows(private, path)
    with Image.open(path) as pixels:
        return pixels.tobytes()


def scroll_samples(private):
    # The capture cost makes these upper bounds on input-to-displayed-frame time.
    private.move(SIDEBAR_WIDTH // 2, SCREEN_HEIGHT // 2)
    previous = read_top_rows(private)
    samples = []
    for index in range(SCROLL_STEPS):
        started = time.monotonic()
        private.scroll(1)

        def changed():
            rows = read_top_rows(private)
            return rows if rows != previous else None

        previous = wait_until(changed, f"wheel input {index + 1} did not scroll",
                              timeout=1, interval=.005)
        samples.append((time.monotonic() - started) * 1000)
    after = private.screenshot("scrolled-4000")
    box = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 3 * TAB_PITCH)
    require(text_positions(after, "Batch", box), "the scrolled list did not paint tab rows")
    return samples


def perf_case(binary, out):
    synthetic_session(out)
    app = ["python", "-c", START_WRAPPER, str(binary)]
    with seat.Seat(app, out, scale=1, env={"RUST_LOG": "browser=debug"}) as private:
        startup = first_frame(private)
        private.wait_for_window("browser")
        samples = scroll_samples(private)
        p95 = quantiles(samples, n=100)[94]
        result = {"tabs": TABS, "first_frame_seconds": round(startup, 3),
                  "scroll_to_painted_frame_ms": {"samples": len(samples),
                      "median": round(median(samples), 2), "p95": round(p95, 2),
                      "max": round(max(samples), 2)}}
        (out / "timings.json").write_text(json.dumps(result, indent=2) + "\n")
        close_window(private)
        log = (out / "app.log").read_text(errors="replace")
        views = re.findall(r"ContainerChanged \{ tab: (\d+),", log)
        require(views == ["0"], f"startup created views for tabs {views}")
    require(startup < STARTUP_LIMIT, f"the first populated frame took {startup:.3f}s")
    require(p95 < P95_SCROLL_FRAME_MS and max(samples) < MAX_SCROLL_FRAME_MS,
            f"scroll blocked; see {out / 'timings.json'}")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", action="append", choices=("restore", "terminate", "crash", "certificates", "perf"),
                        help="run each selected case once, in the order given")
    args = parser.parse_args()
    target = seat.TARGET.resolve() / "debug"
    binary = target / "browser"
    require(binary.is_file() and seat.VPOINTER.is_file(), f"build browser and vpointer in {target}")
    cases = {"restore": restore_case, "terminate": terminate_case, "crash": crash_case,
             "certificates": certificates_case, "perf": perf_case}
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = {}
    for name in dict.fromkeys(args.case or cases):
        try:
            results[name] = cases[name](binary, out / name)
        except (AssertionError, RuntimeError, OSError, subprocess.SubprocessError) as error:
            results[name] = {"error": str(error)}
        print(f"{name}: {results[name]}", flush=True)
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    return int(any("error" in result for result in results.values()))


if __name__ == "__main__":
    raise SystemExit(main())
