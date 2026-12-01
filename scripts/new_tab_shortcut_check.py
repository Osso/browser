"""Check site-assigned new-tab shortcuts with about:config active in a private seat.

Build: cargo build --bin browser --example vpointer
Run:   python scripts/new_tab_shortcut_check.py OUT [--case url|explicit|redirect]
"""

import argparse
from pathlib import Path

from config_check import address_text, region_text
from containers_check import ORANGE, fixture_server, run_seat
from layout import (
    MARGIN,
    PAGE_X,
    PAGE_Y,
    SIDEBAR_WIDTH,
    STYLE,
    TAB_LIST_REGION,
    TAB_LIST_TOP,
    TAB_PITCH,
)
from panels_check import PREFS, prepare_profile
from seat import TARGET
from sidebar_check import PARK, pixels, require
from tab_menu_check import Probe

PLAY = (255, 97, 61)
GREEN = (81, 205, 0)
GOOGLE_AGENT = "ShortcutSeatGoogle/1.0"
CONTAINERS = f'''[[container]]
id = "google"
name = "Google"
color = "orange"
icon = "fingerprint"
sites = ["localhost", "127.0.0.1"]
user_agent = "{GOOGLE_AGENT}"

[[container]]
id = "other"
name = "Other"
color = "green"
icon = "briefcase"
sites = ["127.0.0.2"]
user_agent = "ShortcutSeatOther/1.0"
'''
PANEL = """"session.restore" = false
[panel_layout]
next_id = 1
[[panel_layout.panels]]
id = 0
name = "Youtube"
icon = "play"
color = "red"
[[panel_layout.panels.new_tab_buttons]]
"""
CASES = ("url", "explicit", "redirect")
RECEIPT = 101


def find_shortcut(image, color):
    if "about:config" not in address_text(image) or "about:config" not in region_text(
        image, TAB_LIST_REGION
    ):
        return None
    settings_header = (PAGE_X, PAGE_Y, PAGE_X + 350, PAGE_Y + 95)
    if "search preference name" not in region_text(image, settings_header):
        return None
    button = STYLE["NEW_TAB_BUTTON"]
    left = SIDEBAR_WIDTH - MARGIN - button
    top = TAB_LIST_TOP + TAB_PITCH
    if pixels(image, (left, top, button, button)).count(color) < 8:
        return None
    return left + button // 2, top + button // 2


def check_shortcut(check, case):
    probe = Probe(check.seat, None)
    probe.navigate_url("about:config")
    color = GREEN if case == "explicit" else PLAY
    point = probe.wait(
        "about-config-with-shortcut", lambda image: find_shortcut(image, color)
    )
    require(
        not check.requests.entries,
        f"unexpected traffic before click: {check.requests.entries!r}",
    )
    check.seat.click(*point)
    check.seat.move(*PARK)
    check.storage("EMPTY", receipt=RECEIPT)
    image, rows = check.expect_rows("Birch", label="shortcut-container-marker")
    check.mark(image, rows["Birch"], ORANGE, 3)
    expected_tags = ["shortcut", "destination"] if case == "redirect" else ["shortcut"]
    entries = check.requests.entries
    require(
        [entry["tag"] for entry in entries] == expected_tags,
        f"unexpected requests: {entries!r}",
    )
    require(
        all(entry["user_agent"] == GOOGLE_AGENT for entry in entries),
        f"wrong request identity: {entries!r}",
    )


def run_case(out, binary, case):
    out.mkdir(parents=True)

    def verify_shortcut(check):
        check_shortcut(check, case)

    with fixture_server(out) as requests:
        query = {"receipt": RECEIPT, "tag": "shortcut"}
        if case == "redirect":
            query["redirect"] = requests.probe(
                "Birch", receipt=RECEIPT, tag="destination"
            )
        url = requests.probe("Birch", assigned=True, **query)
        prefs = PREFS + PANEL + f'url = "{url}"\n'
        if case == "explicit":
            prefs += 'container = "other"\n'
        profile = out / "profile"
        prepare_profile(profile, prefs).with_name("containers.toml").write_text(
            CONTAINERS
        )
        run_seat(
            binary,
            out / "seat",
            profile,
            requests,
            (verify_shortcut,),
            itp="true",
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    for case in (args.case,) if args.case else CASES:
        run_case(out / case, args.binary.resolve(), case)
        print(f"PASS {case}; evidence: {out / case}", flush=True)


if __name__ == "__main__":
    main()
