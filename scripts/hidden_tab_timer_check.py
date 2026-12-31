"""Check DOM timer throttling in an ordinary hidden tab on a private Wayland seat.

Run: python scripts/hidden_tab_timer_check.py OUT [--binary PATH]
Build the desktop browser and the vpointer example first.
"""

import argparse
import json
import time
from pathlib import Path
from queue import Empty, Queue

from layout import FIRST_TAB_ROW
from seat import TARGET, RangeHandler, Seat, executable_path, serve_fixtures

HIDDEN_SECONDS = 5
MAX_HIDDEN_TICKS_PER_SECOND = 2
MIN_VISIBLE_TICKS_PER_SECOND = 20

PAGE = """<!doctype html><title>DOM timer probe</title><h1>DOM timer probe</h1>
<script>
let ticks = 0;
let frames = 0;
let hiddenFrames = 0;
setInterval(() => ticks++, 16);
requestAnimationFrame(function frame() {
    frames++;
    if (document.hidden) hiddenFrames++;
    requestAnimationFrame(frame);
});
function report(phase) {
    fetch('/report', {method: 'POST', body: JSON.stringify({
        phase, visibility: document.visibilityState, document: performance.timeOrigin,
        ms: performance.now(), ticks, frames, hiddenFrames,
    })});
}
function sampleVisible(phase) {
    report(phase);
    setTimeout(() => report('sample'), 1000);
}
document.addEventListener('visibilitychange', () => {
    if (document.hidden) report('hidden');
    else sampleVisible('restored');
});
sampleVisible('initial');
</script>
"""


def serve_probe(web, reports):
    class Handler(RangeHandler):
        def do_POST(self):
            if self.path != "/report":
                self.send_error(404)
                return
            report = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            reports.put(report)
            self.send_response(204)
            self.end_headers()

    return serve_fixtures(web, handler=Handler)


def expect_report(reports, phase, visibility, document=None):
    try:
        report = reports.get(timeout=10)
    except Empty:
        raise AssertionError(f"no {phase} report in the {visibility} tab") from None
    if (report["phase"], report["visibility"]) != (phase, visibility):
        raise AssertionError(f"expected {phase}/{visibility}, got {report}")
    if document is not None and report["document"] != document:
        raise AssertionError(f"the probe document was replaced: {report}")
    return report


def check_visible(start, end):
    seconds = (end["ms"] - start["ms"]) / 1000
    ticks = end["ticks"] - start["ticks"]
    frames = end["frames"] - start["frames"]
    if seconds <= 0 or ticks < MIN_VISIBLE_TICKS_PER_SECOND * seconds or frames <= 0:
        raise AssertionError(
            f"{start['phase']}: expected active visible timers and rAF, "
            f"got {ticks} ticks and {frames} frames in {seconds:.2f} s"
        )
    print(f"{start['phase']}: {ticks} ticks and {frames} frames in {seconds:.2f} s")


def check_hidden(start, end):
    seconds = (end["ms"] - start["ms"]) / 1000
    ticks = end["ticks"] - start["ticks"]
    frames = end["hiddenFrames"] - start["hiddenFrames"]
    if (
        seconds < HIDDEN_SECONDS
        or not 0 <= ticks <= MAX_HIDDEN_TICKS_PER_SECOND * seconds
        or frames != 0
    ):
        raise AssertionError(
            f"expected at most {MAX_HIDDEN_TICKS_PER_SECOND} ticks/s and no rAF while "
            f"hidden for {HIDDEN_SECONDS} s; got {ticks} ticks and {frames} frames in {seconds:.2f} s"
        )
    print(f"hidden: {ticks} ticks and {frames} frames in {seconds:.2f} s")


def exercise(seat, origin, reports, osso):
    seat.wait_for_window("browser")
    if osso:
        from osso_engine_check import reopen_first_in_osso

        from web_edit_check import wait_for

        seat.navigate(f"{origin}/start.html")
        wait_for(lambda: "BEGIN" in seat.text(seat.screenshot("begin")).upper(), "start page")
        reopen_first_in_osso(seat)
    seat.navigate(f"{origin}/probe.html")
    initial = expect_report(reports, "initial", "visible")
    document = initial["document"]
    check_visible(initial, expect_report(reports, "sample", "visible", document))

    seat.key("t", ("ctrl",))
    hidden = expect_report(reports, "hidden", "hidden", document)
    time.sleep(HIDDEN_SECONDS)
    seat.click(*FIRST_TAB_ROW)
    restored = expect_report(reports, "restored", "visible", document)
    check_hidden(hidden, restored)
    check_visible(restored, expect_report(reports, "sample", "visible", document))
    seat.run("niri", "msg", "action", "close-window")
    seat.wait_for_app_exit()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "out", type=Path, help="new or empty private seat output directory"
    )
    parser.add_argument(
        "--binary", type=executable_path, default=str(TARGET / "release/browser")
    )
    parser.add_argument("--osso", action="store_true", help="run in an Osso tab")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error(f"output directory must be empty: {out}")

    web = out / "web"
    web.mkdir()
    (web / "probe.html").write_text(PAGE, encoding="utf-8")
    if args.osso:
        (web / "start.html").write_text("<!doctype html><title>Start</title><h1>BEGIN</h1>")
    reports = Queue()
    seat_out = out / "seat"
    with (
        serve_probe(web, reports) as server,
        Seat(
            [str(args.binary)], seat_out, scale=1, env={"HOME": str(seat_out)}
        ) as seat,
    ):
        exercise(seat, f"http://localhost:{server.server_port}", reports, args.osso)
    print(
        "PASS hidden tab throttled timers and paused rAF without replacing the document"
    )


if __name__ == "__main__":
    main()
