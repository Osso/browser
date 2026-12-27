"""Check container storage, site routing and sidebar marks in a private seat.

Run from scripts/: python containers_check.py OUT [--binary PATH]
The first and second seats share only the isolated profile. Keep the screenshots,
OCR observations, HTTP requests and app logs in OUT.
"""

import argparse
import json
import os
import re
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import tomllib
from urllib.parse import parse_qs, urlencode, urlsplit

from layout import GRID_INSET, MARGIN, PAGE_X, PAGE_Y, PANEL_REDDIT, PINNED_SIZE, ROOT
from layout import SCREEN_HEIGHT, SCREEN_WIDTH, SIDEBAR_WIDTH, TAB_LIST_TOP, TAB_PITCH
from seat import FIXTURES, Seat
from sidebar_check import TABS, Check, panel_button, pixels, require, words
from tab_menu_check import Probe, text_positions

ORANGE = (255, 159, 0)
GREEN = (81, 205, 0)
PAGE_TEXT = (PAGE_X + 20, PAGE_Y + 22, 420, 150)
RECEIPT_TEXT = (PAGE_X + 444, PAGE_Y + 23, 160, 50)
PROBE = (FIXTURES / "containers.html").read_bytes()
CONFIG = """[[container]]
id = "alpha"
name = "Alpha"
color = "orange"
icon = "fingerprint"
sites = ["localhost"]

[[container]]
id = "beta"
name = "Beta"
color = "green"
icon = "briefcase"
"""
PREFS = '''"sidebar.hide_empty_panels" = false
"panels.reddit.default_container" = "beta"
"session.restore" = false
'''


class Requests:
    def __init__(self, port, out):
        self.port = port
        self.entries = []
        self.path = out / "requests.json"

    def probe(self, title, *, assigned=False, **query):
        host = "localhost" if assigned else "127.0.0.1"
        return f"http://{host}:{self.port}/probe?{urlencode(dict(title=title, **query))}"

    def record(self, path, headers):
        query = parse_qs(urlsplit(path).query)
        self.entries.append({
            "tag": query.get("tag", [None])[0],
            "host": headers["Host"],
            "cookie": headers.get("Cookie"),
            "user_agent": headers.get("User-Agent"),
            "path": path,
        })

    def expect_one(self, tag, *, cookie=None):
        matches = [entry for entry in self.entries if entry["tag"] == tag]
        require(len(matches) == 1, f"{tag}: expected one request, got {matches!r}")
        require(matches[0]["cookie"] == cookie, f"{tag}: unexpected cookie: {matches[0]!r}")


@contextmanager
def fixture_server(out):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if urlsplit(self.path).path != "/probe":
                self.send_error(404)
                return
            requests.record(self.path, self.headers)
            query = parse_qs(urlsplit(self.path).query)
            if redirect := query.get("redirect"):
                self.send_response(302)
                self.send_header("Location", redirect[0])
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(PROBE)

        def log_message(self, *_):
            return

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        requests = Requests(server.server_port, out)
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield requests
        finally:
            server.shutdown()
            worker.join()
            requests.path.write_text(json.dumps(requests.entries, indent=2))


class ContainersCheck(Check):
    def __init__(self, seat, requests, profile):
        super().__init__(seat, None)
        self.requests = requests
        self.profile = profile
        self.receipt = 100

    def go(self, title, value, *, assigned=False, **query):
        self.receipt += 1
        url = self.requests.probe(title, assigned=assigned, receipt=self.receipt, **query)
        self.seat.key("l", ("ctrl",))
        time.sleep(0.2)
        self.seat.type(url)
        self.seat.key("Return")
        return self.storage(value, receipt=self.receipt)

    def storage(self, value, *, receipt=None):
        expected = f"COOKIE {value} STORAGE {value}"

        def match(image):
            text = " ".join(word for word, *_ in words(image, PAGE_TEXT, factor=1, psm=6))
            seen_receipt = None if receipt is None else " ".join(
                word for word, *_ in words(image, RECEIPT_TEXT, factor=1, psm=7)
            )
            self.observe(image, storage=text, receipt=seen_receipt)
            receipt_matches = receipt is None or seen_receipt == f"LOAD {receipt}"
            return text if expected in text and receipt_matches else None

        return self.wait(f"storage-{value.lower()}", match)[0]

    def mark(self, image, point, color, width):
        edge = SIDEBAR_WIDTH - MARGIN
        band = (edge - 4, point[1] - 4, 4, 9)
        actual = pixels(image, band)
        columns = [column for column in range(4)
                   if all(actual[row * 4 + column] == color for row in range(9))]
        self.observe(image, mark_color=color, columns=columns, band=band)
        require(len(columns) == width, f"expected {width}px of {color} at {band}, got {columns}")

    def open_reddit(self):
        self.seat.click(*PANEL_REDDIT)
        self.seat.key("t", ("ctrl",))


def route_from_shared(check):
    frame = check.requests.probe("Frame", assigned=True, tag="iframe")
    check.go("Atlas", "TEMPVAL", set="TEMPVAL", frame=frame)
    image, rows = check.expect_rows("Atlas", label="iframe-keeps-parent")
    check.requests.expect_one("iframe")
    check.mark(image, rows["Atlas"], ORANGE, 0)

    # Open a child with the new-tab bar; its row and indent must survive routing.
    check.seat.click(125, rows["Atlas"][1] + TAB_PITCH, button="middle")
    check.go("Birch", "TEMPVAL")
    _, before = check.expect_rows("Atlas", "Birch")
    check.go("Cedar", "ALPHA", assigned=True, set="ALPHA", tag="route")
    image, after = check.expect_rows("Atlas", "Cedar", label="routed-same-child-row")
    require(after["Atlas"] == before["Atlas"], f"parent row moved: {before} -> {after}")
    require(after["Cedar"] == before["Birch"], f"child row moved: {before} -> {after}")
    check.mark(image, after["Cedar"], ORANGE, 3)
    check.requests.expect_one("route")
    log = logcheck(check.seat.out)
    child = re.search(r'Title \{ tab: (\d+), title: "Birch" \}', log).group(1)
    require(f'Title {{ tab: {child}, title: "Cedar" }}' in log and
            f'ContainerChanged {{ tab: {child}, container: Some("alpha") }}' in log,
            f"routing replaced child tab ID {child}; see app.log")
    check.go("Cedar", "EMPTY")


def check_open_and_pin(check):
    child = check.requests.probe("Maple", tag="inherited")
    check.go("Cedar", "ALPHA", set="ALPHA", open=child)
    click_open(check)
    _, rows = check.expect_rows("Atlas", "Cedar", "Maple", label="inherited-popup")
    check.storage("ALPHA")
    check.requests.expect_one("inherited", cookie="identity=ALPHA")
    check.drag("Maple", rows, lambda *_: (GRID_INSET + PINNED_SIZE // 2,
                                           TAB_LIST_TOP + PINNED_SIZE // 2))
    image, _ = check.expect_rows("Atlas", "Cedar", label="pinned-container")
    tile = (GRID_INSET, TAB_LIST_TOP + PINNED_SIZE - 4, PINNED_SIZE, 4)
    color_count = pixels(image, tile).count(ORANGE)
    check.observe(image, pinned_orange_pixels=color_count)
    require(color_count >= 30, f"missing pinned container line in {image.name}")


def click_open(check):
    check.seat.click(PAGE_X + 155, PAGE_Y + 133)
    check.seat.move(SCREEN_WIDTH - 100, 500)


def check_isolation(check):
    check.open_reddit()
    check.go("Ember", "EMPTY")
    image, rows = check.expect_rows("Ember", label="panel-default-beta-isolated")
    check.mark(image, rows["Ember"], GREEN, 3)
    popup = check.requests.probe("Delta", assigned=True, tag="assigned-popup")
    check.go("Ember", "BETA", set="BETA", open=popup)
    click_open(check)
    check.storage("ALPHA")
    image, rows = check.expect_rows("Ember", "Delta", label="popup-site-overrides-opener")
    check.mark(image, rows["Delta"], ORANGE, 3)
    check.requests.expect_one("assigned-popup", cookie="identity=ALPHA")


def check_redirect(check):
    _, rows = check.expect_rows("Ember", "Delta")
    check.seat.click(135, rows["Ember"][1])
    check.storage("BETA")
    to = check.requests.probe("Ember", assigned=True, tag="redirect-destination",
                              receipt=check.receipt + 1)
    check.go("Ember", "ALPHA", redirect=to, tag="redirect-origin")
    image, rows = check.expect_rows("Ember", "Delta", label="redirect-routes-current-tab")
    check.mark(image, rows["Ember"], ORANGE, 3)
    check.requests.expect_one("redirect-origin", cookie="identity=BETA")
    check.requests.expect_one("redirect-destination", cookie="identity=ALPHA")


def check_symbol_subdomain_redirect(check):
    # A new tab's first load redirects to a site subdomain. WebKit reports the blocked redirect
    # with the origin URL, and WHATWG hosts allow labels such as "a~b".
    check.open_reddit()
    host = f"a~b.localhost:{check.requests.port}"
    to = f"http://{host}/probe?" + urlencode(
        dict(title="Maple", tag="symbol-destination", receipt=check.receipt + 1))
    check.go("Maple", "EMPTY", redirect=to, tag="symbol-origin")
    image, rows = check.expect_rows("Ember", "Delta", "Maple", label="symbol-subdomain-routes-to-site")
    check.mark(image, rows["Maple"], ORANGE, 3)
    check.requests.expect_one("symbol-origin", cookie="identity=BETA")
    destination = [entry for entry in check.requests.entries if entry["tag"] == "symbol-destination"]
    require([entry["host"] for entry in destination] == [host], f"symbol subdomain requests: {destination!r}")


def restart_and_read(check):
    check.go("Atlas", "TEMPVAL", tag="shared-restart")
    check.requests.expect_one("shared-restart", cookie="identity=TEMPVAL")
    check.go("Cedar", "ALPHA", assigned=True, tag="alpha-restart")
    check.requests.expect_one("alpha-restart", cookie="identity=ALPHA")
    check.go("Cedar", "ALPHA", tag="alpha-unassigned-restart")
    check.requests.expect_one("alpha-unassigned-restart", cookie="identity=ALPHA")
    check.open_reddit()
    check.go("Ember", "BETA", tag="beta-restart")
    check.requests.expect_one("beta-restart", cookie="identity=BETA")


def check_moved_branch_containers(check):
    child = check.requests.probe("Delta", assigned=True, tag="branch-child-before")
    check.go("Ember", "BETA", open=child)
    click_open(check)
    check.storage("ALPHA")
    check.requests.expect_one("branch-child-before", cookie="identity=ALPHA")
    _, rows = check.expect_rows("Ember", "Delta")
    check.drag("Ember", rows, lambda image, _: panel_button(image, TABS))
    check.seat.click(*panel_button(check.snap("after-branch-drop"), TABS))
    image, rows = check.expect_rows("Cedar", "Ember", "Delta", label="moved-container-branch")
    check.mark(image, rows["Ember"], GREEN, 3)
    check.mark(image, rows["Delta"], ORANGE, 3)
    # Both requests use the same unassigned host: site routing cannot repair a lost assignment.
    for title, identity in (("Ember", "BETA"), ("Delta", "ALPHA")):
        check.seat.click(135, rows[title][1])
        tag = f"moved-branch-{title.lower()}"
        check.go(title, identity, tag=tag)
        check.requests.expect_one(tag, cookie=f"identity={identity}")


def check_live_container_edit(check):
    seat = check.seat
    menu = Probe(seat, None)
    seat.key("t", ("ctrl",))
    plus_y = TAB_LIST_TOP + 2 * TAB_PITCH + TAB_PITCH // 2
    menu.context((8, plus_y), "New container")
    menu.choose("New container")
    sidebar = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - TAB_LIST_TOP)

    def label(text):
        return menu.wait(text.replace(" ", "-"), lambda image: next(iter(text_positions(image, text, sidebar)), None))

    label("Container name")
    seat.type("Desk Test")
    _, agent_y = label("User agent (optional)")
    seat.click(SIDEBAR_WIDTH // 2, agent_y + 24)
    seat.type("BrowserSeatIdentity/1.0")
    seat.click(*label("Create"))
    check.go("Atlas", "EMPTY", tag="edited-user-agent")
    matches = [entry for entry in check.requests.entries if entry["tag"] == "edited-user-agent"]
    require(len(matches) == 1 and matches[0]["user_agent"] == "BrowserSeatIdentity/1.0", matches)
    require('container: Some("identity-1")' in logcheck(seat.out), "new tab did not use the created identity")


def check_live_container_removal(check):
    seat = check.seat
    config = check.profile / "config/browser"
    data = check.profile / "data/browser/containers/identity-1/data"
    route_file = config / "prefs.toml"
    require(tomllib.loads(route_file.read_text())["panels.youtube.default_container"] == "identity-1",
            "precondition: the panel still refers to the test container")
    require(data.is_dir(), "the named WebKit session was not created")
    check.expect_rows("Atlas", label="container-tab-before-removal")
    menu = Probe(seat, None)
    plus_y = TAB_LIST_TOP + 3 * TAB_PITCH + TAB_PITCH // 2
    menu.context((8, plus_y), "Manage containers")
    menu.choose("Manage containers")
    sidebar = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - TAB_LIST_TOP)

    def label(text):
        return menu.wait(text.replace(" ", "-"), lambda image: next(iter(text_positions(image, text, sidebar)), None))

    seat.click(*label("Desk Test"))
    seat.click(*label("Remove"))
    label("Confirm remove")
    require("identity-1" in (config / "containers.toml").read_text(), "removed without confirmation")
    seat.click(*label("Confirm remove"))
    label("Manage containers")
    seat.click(*label("Cancel"))
    menu.wait("container-tab-closed", lambda image: not text_positions(image, "Atlas", sidebar) or None)
    require("identity-1" not in (config / "containers.toml").read_text(), "container definition survived")
    require("panels.youtube.default_container" not in tomllib.loads(route_file.read_text()), "stale panel container preference")
    require(data.is_dir(), "removal deleted the existing WebKit storage")


def write_first_profile(profile):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(CONFIG)
    (config / "prefs.toml").write_text(PREFS)


def run_seat(binary, out, profile, requests, actions, *, itp):
    env = {f"XDG_{key.upper()}_HOME": str(profile / key) for key in ("cache", "config", "data")}
    env["RUST_LOG"] = "browser=debug,warn"
    with Seat([str(binary)], out, env=env, scale=1.0) as seat:
        check = ContainersCheck(seat, requests, profile)
        try:
            seat.wait_for_window("browser")
            for action in actions:
                action(check)
                print(f"PASS {action.__name__}", flush=True)
            seat.run("niri", "msg", "action", "close-window")
            seat.wait_for_app_exit()
        finally:
            (out / "observations.json").write_text(json.dumps(check.observations, indent=2))
    log = logcheck(out)
    # Default session, the two fixture containers and the permanent Agent container.
    require(f"webkit ITP enabled: [{', '.join([itp] * 4)}]" in log,
            f"ITP did not apply to all four sessions; see {out / 'app.log'}")
    require(not any(problem in log for problem in ("CRITICAL", "panicked", "ERROR browser")),
            f"browser reported an error in {out / 'app.log'}")


def logcheck(out):
    return (out / "app.log").read_text(errors="replace")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("--binary", type=Path, default=target / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    profile = out / "profile"
    write_first_profile(profile)
    with fixture_server(out) as requests:
        actions = (route_from_shared, check_open_and_pin, check_isolation, check_redirect,
                   check_symbol_subdomain_redirect)
        run_seat(args.binary, out / "01-write", profile, requests, actions, itp="true")
        prefs = profile / "config/browser/prefs.toml"
        prefs.write_text(PREFS + '"privacy.tracking_prevention" = false\n')
        run_seat(args.binary, out / "02-read", profile, requests, (restart_and_read, check_moved_branch_containers), itp="false")
        edited = out / "edited-profile"
        write_first_profile(edited)
        prefs = edited / "config/browser/prefs.toml"
        prefs.write_text(PREFS + '"panels.youtube.default_container" = "identity-1"\n')
        run_seat(args.binary, out / "03-edit", edited, requests,
                 (check_live_container_edit, check_live_container_removal), itp="true")
    for name in ("alpha", "beta"):
        root = profile / "data/browser/containers" / name / "data"
        require((root / "cookies.sqlite").is_file(), f"no cookie database in {root}")
        cache = profile / "cache/browser/containers" / name
        require(cache.is_dir(), f"no cache directory at {cache}")
    print(f"PASS session data and cache paths; evidence: {out}")


if __name__ == "__main__":
    main()
