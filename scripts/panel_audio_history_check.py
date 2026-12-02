"""Verify the panel audio badge's right-click activation in a private seat."""

import argparse
from pathlib import Path
from threading import Thread

from layout import DOCUMENT_CROP, NAV_HEIGHT, SIDEBAR_TOP, STYLE, panel_nav_slot
from panels_check import PREFS, ROWS, prepare_profile, run_seat
from seat import TARGET
from sidebar_check import pixels, require
from tab_menu_check import CTRL, DocumentServer

PREFERENCES = PREFS + '''"sidebar.nav_layout" = "panel-0 panel-1"
"tabs.activate_last_on_panel_switch" = false
"mouse.tabsSecondClickActPrev" = true
"mouse.tabsSecondClickActPrevPanelOnly" = true
"mouse.tabsSecondClickActPrevNoUnload" = true
[panel_layout]
next_id = 2
[[panel_layout.panels]]
id = 0
name = "Media"
[[panel_layout.panels]]
id = 1
name = "Other"
'''


def expect_page(probe, step, heading):
    text = probe.page(heading)
    probe.observations[step] = text
    probe.seat.screenshot(step)


def start_media(probe, fixture, ready, playing):
    probe.navigate_url(f"http://127.0.0.1:{probe.server.server_port}/{fixture}")
    probe.page(ready)
    offset = len(probe.engine_log())
    probe.press_text("Start tone", DOCUMENT_CROP)
    probe.page(playing)
    probe.audio(offset, (True, False))


def check(probe):
    size = STYLE["AUDIO_ICON_SIZE"]
    badge = (0, SIDEBAR_TOP + NAV_HEIGHT - size - STYLE["MARGIN"], size, size)
    position = (badge[0] + size // 2, badge[1] + size // 2)
    other_panel = panel_nav_slot(1, 2)
    quiet = pixels(probe.seat.screenshot("quiet-panel"), badge)
    start_media(probe, "audio.html", "Audio ready", "Audio running")
    probe.wait("panel-audio-visible", lambda image: pixels(image, badge) != quiet or None)
    probe.seat.key("t", CTRL)
    start_media(probe, "appearance-media-frame.html", "Media ready", "Media playing")

    def jump(step, heading):
        probe.seat.click(*position, button="right")
        expect_page(probe, step, heading)

    jump("first-media-tab", "Audio running")
    jump("previous-media-tab", "Media playing")
    probe.seat.click(*other_panel)
    probe.navigate("Birch", new=True)
    jump("media-from-other-panel", "Audio running")
    jump("previous-other-panel", "Birch document")
    jump("media-before-plain-click", "Audio running")
    probe.press_text("Audio Probe", ROWS)
    expect_page(probe, "plain-click-stays-in-panel", "Media playing")

    probe.seat.click(*other_panel)
    probe.activate("Birch")
    jump("media-before-unload", "Audio running")
    probe.seat.click(*other_panel)
    expect_page(probe, "panel-switch-without-activation", "Audio running")
    before = probe.server.count("Birch")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch"))
    probe.choose("Unload")
    probe.retired(offset, [2])
    jump("previous-unloaded-tab", "Birch document")
    probe.expect_load("Birch", before)
    require(probe.server.count("Birch") == before + 1, "the unloaded tab did not reload once")

    jump("media-before-close", "Audio running")
    probe.seat.click(*other_panel)
    probe.seat.click(*probe.row("Birch"), button="middle")
    probe.rows()
    jump("previous-live-tab-skips-closed-entry", "Media playing")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    prepare_profile(out / "profile", PREFERENCES)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        run_seat(args.binary.resolve(), server, out / "seat", out / "profile", check)
        server.shutdown()
    print(f"PASS: panel audio activation history; evidence: {out / 'seat'}")


if __name__ == "__main__":
    main()
