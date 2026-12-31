"""Check offscreen opacity or opacity-plus-brightness animation on a private seat.

Use the installed Halcyon engine. Build the browser and the vpointer example first.
"""

import argparse
import re
import time
from pathlib import Path

from PIL import Image, ImageChops

from layout import PAGE_X, PAGE_Y
from seat import TARGET, Seat, executable_path, serve_fixtures
from test_page_process_exit import web_processes

HALCYON = Path.home() / ".local/libexec/browser/halcyon"
SAMPLE_SECONDS = 5
POLL_SECONDS = 0.1
# The unthrottled offscreen baseline is about 330 voluntary switches/s.
MAX_OFFSCREEN_SWITCHES_PER_SECOND = 50
MIN_VISIBLE_SWITCHES_PER_SECOND = 150
MIN_VISIBLE_COLOR_SPAN = 32
SCROLL_BUTTON = (PAGE_X + 180, PAGE_Y + 60)

PAGE = (
    """<!doctype html><html lang="en"><meta charset="utf-8">
<title>Offscreen opacity probe</title>
<style>
body { margin: 0; min-height: calc(60000px + 100vh); background: white; color: black; }
#top, #box { position: absolute; left: 32px; width: 80px; height: 80px; }
#top { top: 0; background: black; }
#finite { position: absolute; top: 45000px; width: 50px; height: 50px; background: red; animation: fade 1s linear 2; }
#box { top: 60000px; background: red; animation: fade 1s linear infinite alternate; }
@keyframes fade { from { opacity: 1; } to { opacity: .25; } }
#box.brightness { animation-name: fade-brightness; }
@keyframes fade-brightness {
    from { opacity: 1; filter: brightness(.25); }
    to { opacity: .25; filter: brightness(.75); }
}
p { margin: 0 0 0 260px; line-height: 24px; }
button { position: fixed; left: 128px; top: 40px; width: 110px; height: 40px; }
</style>
<div id="top"></div><div id="finite"></div><div id="box"></div><button type="button">Scroll</button>
"""
    + "".join(f"<p>Stationary row {row}</p>\n" for row in range(1, 501))
    + """
<script>
const topMarker = document.querySelector('#top');
const box = document.querySelector('#box');
const finite = document.querySelector('#finite');
let iterations = 0;
let ended = false;
let startedAt;
function markReady() {
    if (ended && startedAt != null && scrollY === 0) topMarker.style.background = 'blue';
}
finite.onanimationiteration = () => iterations++;
finite.onanimationend = () => {
    ended = iterations === 1;
    markReady();
};
box.onanimationiteration = event => {
    if (event.elapsedTime < 3 || scrollY !== 0) return;
    startedAt = box.getAnimations()[0].startTime;
    // Stop running JS each second before measuring the otherwise idle page.
    box.onanimationiteration = null;
    markReady();
};
const observer = new IntersectionObserver(() => {});
document.querySelectorAll('p').forEach(row => observer.observe(row));
document.querySelector('button').addEventListener('click', event => {
    const animation = box.getAnimations()[0];
    if (startedAt == null || animation.startTime !== startedAt)
        topMarker.style.background = 'black';
    event.currentTarget.blur();
    (scrollY === 0 ? box : topMarker).scrollIntoView({block: 'start', behavior: 'instant'});
});
</script>
"""
)


def thread_switches(pid):
    counts = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            # Field 22 follows comm (which can contain spaces and parentheses).
            start = (task / "stat").read_bytes().rsplit(b")", 1)[1].split()[19]
            status = (task / "status").read_bytes()
        except (FileNotFoundError, ProcessLookupError):
            continue  # This thread exited during the scan.
        match = re.search(rb"^voluntary_ctxt_switches:\s*(\d+)$", status, re.M)
        if match is None:
            raise AssertionError(f"no voluntary switch counter in {task}/status")
        counts[task.name, start] = int(match[1])
    if not any(tid == str(pid) for tid, _ in counts):
        raise AssertionError(f"WPEWebProcess {pid} exited during sampling")
    return counts


def measure_switches(pid):
    previous = thread_switches(pid)
    start = time.monotonic()
    total = 0
    while True:
        time.sleep(POLL_SECONDS)
        current = thread_switches(pid)
        seconds = time.monotonic() - start
        # Keep deltas already observed for exited threads. New threads start at zero.
        total += sum(
            count - previous.get(thread, 0) for thread, count in current.items()
        )
        if seconds >= SAMPLE_SECONDS:
            return total, seconds
        previous = current


def capture_page(seat, label):
    # Exclude browser chrome, the scrollbar, and the rounded page edges.
    with Image.open(seat.screenshot(label)) as image:
        return image.crop(
            (PAGE_X + 8, PAGE_Y + 8, image.width - 28, image.height - 8)
        ).convert("RGB")


def marker_pixel(page):
    return page.getpixel((72 - 8, 40 - 8))


def marker_matches(color, visible, brightness):
    if not visible:
        return color == (0, 0, 255)
    red, green, blue = color
    expected_red = green < red < 255 if brightness else red == 255
    return expected_red and green == blue and green <= 200


def wait_for_marker(seat, label, visible, brightness):
    deadline = time.monotonic() + 12
    while True:
        color = marker_pixel(capture_page(seat, f"{label}-ready"))
        if marker_matches(color, visible, brightness):
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"{label}: expected fixture marker; saw {color}")
        time.sleep(0.2)


def measure_phase(seat, pid, label, visible, brightness):
    before = capture_page(seat, f"{label}-before")
    # Do not request screencopies inside the activity window.
    total, seconds = measure_switches(pid)
    after = [capture_page(seat, f"{label}-after")]
    if visible:
        for index in range(1, 5):
            time.sleep(0.35)
            after.append(capture_page(seat, f"{label}-after-{index}"))
    colors = [marker_pixel(page) for page in [before, *after]]
    if not all(marker_matches(color, visible, brightness) for color in colors):
        raise AssertionError(f"{label}: unexpected fixture marker colors: {colors}")
    greens = [color[1] for color in colors]
    span = max(greens) - min(greens)
    brightness_ok = True
    brightness_detail = ""
    if visible and brightness:
        # Remove the white background contribution and undo the opacity blend.
        reds = [255 * (red - green) / (255 - green) for red, green, _ in colors]
        brightness_span = max(reds) - min(reds)
        brightness_ok = brightness_span >= MIN_VISIBLE_COLOR_SPAN
        brightness_detail = f"; marker unblended red span: {brightness_span:.1f}"
    changed = any(ImageChops.difference(before, page).getbbox() for page in after)
    rate = total / seconds
    print(
        f"{label}: {total} voluntary switches in {seconds:.2f} s ({rate:.1f}/s); "
        f"viewport changed: {changed}; marker green span: {span}{brightness_detail}",
        flush=True,
    )
    if visible:
        passed = (
            span >= MIN_VISIBLE_COLOR_SPAN
            and brightness_ok
            and rate >= MIN_VISIBLE_SWITCHES_PER_SECOND
        )
    else:
        passed = not changed and rate < MAX_OFFSCREEN_SWITCHES_PER_SECOND
    return before, passed


def exercise(seat, url, brightness):
    seat.wait_for_window("browser")
    seat.navigate(url)
    pages = []
    failures = []
    pid = None
    for label, visible in (
        ("offscreen-before", False),
        ("visible", True),
        ("offscreen-after", False),
    ):
        if pages:
            seat.click(*SCROLL_BUTTON)
            seat.move(PAGE_X + 120, PAGE_Y + 120)
        wait_for_marker(seat, label, visible, brightness)
        # Even the static control stays busy for several seconds after scrolling.
        time.sleep(7)
        processes = web_processes(seat)
        if len(processes) != 1 or (pid is not None and processes != {pid}):
            raise AssertionError(
                f"{label}: expected one unchanged private web process; found {processes}"
            )
        (pid,) = processes
        if not Path(f"/proc/{pid}/exe").samefile(
            HALCYON / "libexec/wpe-webkit-2.0/WPEWebProcess"
        ):
            raise AssertionError(
                f"{label}: PID {pid} is not the installed Halcyon web process"
            )
        page, passed = measure_phase(seat, pid, label, visible, brightness)
        pages.append(page)
        if not passed:
            failures.append(label)
    if web_processes(seat) != {pid}:
        raise AssertionError("private web process changed during the final phase")
    if ImageChops.difference(pages[0], pages[-1]).getbbox():
        failures.append("restored viewport differs from the initial viewport")
    if failures:
        channels = "green and unblended red" if brightness else "green"
        raise AssertionError(
            f"Failed: {', '.join(failures)}. Expected unchanged offscreen pixels and "
            f"<{MAX_OFFSCREEN_SWITCHES_PER_SECOND}/s; visible marker {channels} "
            f"span >={MIN_VISIBLE_COLOR_SPAN} and activity >={MIN_VISIBLE_SWITCHES_PER_SECOND}/s."
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "out", type=Path, help="new or empty private seat output directory"
    )
    parser.add_argument(
        "--binary", type=executable_path, default=str(TARGET / "release/browser")
    )
    parser.add_argument(
        "--brightness",
        action="store_true",
        help="animate opacity and brightness together",
    )
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error(f"output directory must be empty: {out}")

    web = out / "web"
    web.mkdir()
    page = (
        PAGE.replace('id="box"', 'id="box" class="brightness"')
        if args.brightness
        else PAGE
    )
    (web / "probe.html").write_text(page, encoding="utf-8")
    seat_out = out / "seat"
    with (
        serve_fixtures(web) as server,
        Seat(
            [str(args.binary)],
            seat_out,
            scale=1,
            env={"HOME": str(seat_out), "LD_LIBRARY_PATH": str(HALCYON / "lib")},
        ) as seat,
    ):
        exercise(
            seat, f"http://127.0.0.1:{server.server_port}/probe.html", args.brightness
        )
    print("PASS offscreen animation stayed quiet and resumed when visible")


if __name__ == "__main__":
    main()
