"""Exercise the address toolbar in an isolated, scale-1 Wayland seat.

Build: cargo build --release --bins && cargo build --bins --examples
Run: python scripts/toolbar_check.py OUT_DIR [--binary PATH]
The Stop/Reload check uses rsvg-convert to compare the two rendered icons.
Use a fresh OUT_DIR for each run. Screenshots, log and results stay there.
"""

import argparse
import base64
import io
import json
import re
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path

from PIL import Image, ImageOps

from layout import (
    ADDRESS_REGION,
    BACK,
    FORWARD,
    HISTORY_ROW,
    RELOAD,
    ROOT,
    SEARCH_ROW,
    SIDEBAR_EMPTY,
    STYLE,
    SUGGESTIONS,
    page_crop,
)
from seat import RangeHandler, Seat, read_image_text, serve_fixtures

PAGE_HEADING = page_crop(2, 5, 540, 100)
LOADING_EVENT = re.compile(r"Loading \{ tab: (\d+), loading: (true|false) \}")
ICON_SIZE = STYLE["TOOLBAR_NAV_ICON"]
FAVICON_COLOR = (255, 0, 255)


def solid_png(color):
    data = io.BytesIO()
    Image.new("RGB", (32, 32), color).save(data, "PNG")
    return "data:image/png;base64," + base64.b64encode(data.getvalue()).decode()


FAVICON = solid_png(FAVICON_COLOR)


class DelayedPage:
    """Hold the main HTTP response until the test finishes or abandons it."""

    def __init__(self, name):
        self.path = f"/toolbar-delayed-{name}.html"
        self.arrived = threading.Event()
        self.unblock = threading.Event()
        self.done = threading.Event()
        self.duplicate = threading.Event()
        self.lock = threading.Lock()
        self.body = None

    def respond(self, handler):
        with self.lock:
            if self.arrived.is_set():
                self.duplicate.set()
                return
            self.arrived.set()
        try:
            if not self.unblock.wait(timeout=45) or self.body is None:
                return
            handler.connection.settimeout(2)
            handler.send_response(200)
            handler.send_header("Content-Type", "text/html; charset=utf-8")
            handler.send_header("Content-Length", str(len(self.body)))
            handler.end_headers()
            handler.wfile.write(self.body)
        finally:
            self.done.set()

    def finish(self):
        self.body = b"<!doctype html><title>Delayed Fixture</title><h1>DELAYED FIXTURE READY</h1>"
        self.unblock.set()

    def assert_pending(self):
        if not self.arrived.is_set() or self.unblock.is_set() or self.done.is_set():
            raise AssertionError(
                f"{self.path}: expected the server to still hold the response"
            )
        if self.duplicate.is_set():
            raise AssertionError(f"{self.path}: unexpected second request")


@contextmanager
def toolbar_server(directory, *pages):
    delayed = {page.path: page for page in pages}

    class ToolbarHandler(RangeHandler):
        def do_GET(self):
            if self.path in delayed:
                delayed[self.path].respond(self)
            else:
                super().do_GET()

    server = serve_fixtures(directory, handler=ToolbarHandler)
    try:
        yield f"http://127.0.0.1:{server.server_address[1]}"
    finally:
        for page in pages:
            page.unblock.set()
        server.shutdown()
        server.server_close()
        for page in pages:
            if page.arrived.is_set() and not page.done.wait(timeout=3):
                raise RuntimeError(f"{page.path}: fixture handler did not exit")


def toolbar_mask(name):
    svg = ROOT / "assets/icons" / f"toolbar-{name}.svg"
    png = subprocess.run(
        ["rsvg-convert", "-w", str(ICON_SIZE), "-h", str(ICON_SIZE), str(svg)],
        capture_output=True,
        check=True,
        timeout=5,
    ).stdout
    with Image.open(io.BytesIO(png)) as image:
        return [v / 255 for v in image.convert("RGBA").getchannel("A").tobytes()]


def toolbar_icon_errors(image, masks):
    x, y = RELOAD
    left, top = x - ICON_SIZE // 2, y - ICON_SIZE // 2
    with Image.open(image) as source:
        gray = source.convert("L")
        background = gray.getpixel((left - 2, top - 2))
        samples = gray.crop((left, top, left + ICON_SIZE, top + ICON_SIZE)).tobytes()
    # Compare shape rather than color or brightness alone.
    contrast = max(samples) - background
    if contrast < 80:
        return dict.fromkeys(masks, 1.0)
    actual = [max(0, value - background) / contrast for value in samples]
    return {
        name: round(sum(abs(a - b) for a, b in zip(actual, mask)) / len(mask), 3)
        for name, mask in masks.items()
    }


def ocr(image: Path, bounds, psm=6):
    with Image.open(image) as source:
        crop = ImageOps.autocontrast(source.crop(bounds).convert("L"))
    crop = crop.resize((crop.width * 2, crop.height * 2))
    data = io.BytesIO()
    crop.save(data, format="PNG")
    return read_image_text(image, "--psm", str(psm), crop=data.getvalue()).lower().strip()


def icon_brightness(image: Path, center):
    x, y = center
    with Image.open(image) as source:
        return source.crop((x - 9, y - 9, x + 9, y + 9)).convert("L").getextrema()[1]


def fixtures(directory: Path):
    for name, title in [("alpha", "Alpha Fixture"), ("beta", "Beta Fixture")]:
        (directory / f"toolbar-{name}.html").write_text(
            f'<!doctype html><title>{title}</title><link rel="icon" href="{FAVICON}">'
            f"<h1>{title.upper()}</h1>"
        )
    for name in ("reload", "reopen"):
        (directory / f"toolbar-{name}.html").write_text(f"""<!doctype html>
<title>{name.title()} Fixture</title><h1 id="counter"></h1>
<script>
const loads = Number(sessionStorage.getItem(location.pathname) || 0) + 1;
sessionStorage.setItem(location.pathname, loads);
document.getElementById('counter').textContent = 'LOAD COUNT ' + loads;
</script>""")


class ToolbarCheck:
    def __init__(self, seat: Seat, base: str):
        self.seat = seat
        self.base = base
        self.log_path = seat.out / "app.log"
        self.results = []
        self.image = None

    def snapshot(self):
        self.image = self.seat.screenshot(self.label)
        return self.image

    def check(self, name, action):
        self.label = f"{len(self.results) + 1:02d}-{name}"
        self.image = None
        try:
            seen = action()
            self.snapshot()
            result = {"check": name, "status": "PASS", "seen": seen}
        except (AssertionError, RuntimeError, subprocess.SubprocessError) as error:
            result = {"check": name, "status": "FAIL", "seen": str(error)}
            try:
                self.snapshot()
            except (RuntimeError, subprocess.SubprocessError) as screenshot_error:
                result["screenshot_error"] = str(screenshot_error)
        if self.image:
            result["screenshot"] = str(self.image)
        self.results.append(result)
        print(f"{result['status']} {name}: {result['seen']}", flush=True)

    def wait(self, probe, timeout=10):
        deadline = time.monotonic() + timeout
        while True:
            matched, seen = probe()
            if matched:
                return seen
            if time.monotonic() >= deadline:
                raise AssertionError(seen)
            time.sleep(0.2)

    def log(self):
        return self.log_path.read_text(errors="replace")

    def type_address(self, text):
        self.seat.key("l", ("ctrl",))
        self.seat.type(text)

    def navigate(self, text):
        self.type_address(text)
        self.seat.key("Return")

    def location(self, url, action):
        offset = len(self.log())
        action()
        # WebKit can append a single slash to a bare hostname.
        pattern = re.compile(r'Uri \{ tab: \d+, uri: "' + re.escape(url) + r'/?"')

        def probe():
            log = self.log()[offset:]
            match = pattern.search(log)
            events = [line for line in log.splitlines() if "Uri {" in line]
            return bool(match), match.group() if match else f"expected {url}; URI events: {events}"

        return self.wait(probe)

    def nav_buttons(self, back, forward):
        def probe():
            image = self.snapshot()
            values = (icon_brightness(image, BACK), icon_brightness(image, FORWARD))
            # Dark theme: disabled #8a8a8a, enabled #eeeeee.
            states = tuple(100 <= value < 175 if not enabled else value >= 190
                           for value, enabled in zip(values, (back, forward)))
            return all(states), f"back/forward brightness={values}; expected enabled={(back, forward)}"

        return self.wait(probe)

    def page_heading(self, expected):
        def probe():
            text = ocr(self.snapshot(), PAGE_HEADING)
            return expected in text, f"expected {expected!r}; OCR: {text!r}"

        return self.wait(probe)

    def fixture_url(self, name):
        return f"{self.base}/toolbar-{name}.html"

    def visit(self, name):
        url = self.fixture_url(name)
        return self.location(url, lambda: self.navigate(url))

    def two_pages(self):
        self.visit("alpha")
        self.page_heading("alpha fixture")
        self.visit("beta")
        self.page_heading("beta fixture")
        return self.nav_buttons(True, False)

    def travel(self, name, action, back, forward):
        event = self.location(self.fixture_url(name), action)
        self.page_heading(f"{name} fixture")
        self.seat.move(*SIDEBAR_EMPTY)
        return f"{event}; {self.nav_buttons(back, forward)}"

    def reload(self, name="reload"):
        self.visit(name)
        before = self.page_heading("load count 1")
        self.seat.screenshot(f"{self.label}-before-click")
        self.seat.click(*RELOAD)
        after = self.page_heading("load count 2")
        return f"{before}; {after}"

    def loading_icon(self, tab, offset, name, phase, masks):
        expected = "true" if name == "stop" else "false"

        def probe():
            events = [
                loading
                for event_tab, loading in LOADING_EVENT.findall(self.log()[offset:])
                if event_tab == tab
            ]
            image = self.seat.screenshot(f"{self.label}-{phase}")
            errors = toolbar_icon_errors(image, masks)
            best, other = sorted(errors, key=errors.get)
            matches = (
                best == name
                and errors[best] < 0.15
                and errors[other] - errors[best] > 0.04
            )
            return (
                events[-1:] == [expected] and matches,
                f"{phase}: tab {tab} loading events={events}, expected {name}, icon errors={errors}",
            )

        return self.wait(probe)

    def start_delayed(self, page, phase, masks):
        offset = len(self.log())
        url = self.base + page.path
        event = self.location(url, lambda: self.navigate(url))
        tab = re.search(r"tab: (\d+)", event).group(1)
        if not page.arrived.wait(timeout=10):
            raise AssertionError(f"{page.path}: server did not receive the request")
        seen = self.loading_icon(tab, offset, "stop", phase, masks)
        page.assert_pending()
        return tab, seen

    def reload_icon_becomes_stop(self, finishing, stopping):
        self.seat.move(*SIDEBAR_EMPTY)
        masks = {name: toolbar_mask(name) for name in ("stop", "reload")}
        tab, before_finish = self.start_delayed(finishing, "finishing-stop", masks)
        offset = len(self.log())
        finishing.finish()
        heading = self.page_heading("delayed fixture ready")
        after_finish = self.loading_icon(
            tab, offset, "reload", "finished-reload", masks
        )

        tab, before_stop = self.start_delayed(stopping, "stopping-stop", masks)
        offset = len(self.log())
        self.seat.click(*RELOAD)
        self.seat.move(*SIDEBAR_EMPTY)
        after_stop = self.loading_icon(tab, offset, "reload", "stopped-reload", masks)
        stopping.assert_pending()
        return "; ".join(
            (
                before_finish,
                heading,
                after_finish,
                before_stop,
                after_stop,
                "server still held the stopped response",
            )
        )

    def history_suggestions(self, name):
        url = self.fixture_url(name)
        history = self.seat.out / "data/browser/history.jsonl"

        def recorded():
            data = history.read_text() if history.exists() else ""
            return url in data, f"expected history record {url}"

        self.wait(recorded)
        prefix = url.removeprefix("http://").removesuffix(".html")
        self.type_address(prefix)

        def probe():
            text = ocr(self.snapshot(), HISTORY_ROW)
            # The host, full path (including .html), and title distinguish
            # the history row from the typed-target suggestion.
            target = url.removeprefix("http://")
            return (f"{name} fixture" in text and target in re.sub(r"\s+", "", text),
                    f"history row OCR: {text!r}")

        return self.wait(probe)

    def history_selection(self, name, key):
        def select():
            self.seat.key(key)
            self.seat.key("Return")

        return self.location(self.fixture_url(name), select)

    def address_text(self, expected):
        text = re.sub(r"\s+", "", ocr(self.snapshot(), ADDRESS_REGION, psm=7))
        return expected == text, f"expected {expected!r}; address OCR: {text!r}"

    def completion(self):
        self.visit("alpha")
        self.type_address("127.0")
        address = self.base.removeprefix("http://") + "/"
        return self.wait(lambda: self.address_text(address))

    def suggestion_favicons(self):
        def probe():
            image = Image.open(self.snapshot()).convert("RGB")
            left, _, _, bottom = SUGGESTIONS
            column = image.crop((left - 40, SUGGESTIONS[1], left + 40, bottom))
            pixels = sum(pixel == FAVICON_COLOR for pixel in column.get_flattened_data())
            rows = pixels / STYLE["SUGGESTION_ICON"] ** 2
            return rows > 1.8, f"favicon area of {rows:.1f} rows"

        return self.wait(probe)

    def completion_follows_selection(self):
        self.seat.key("Down")
        self.wait(lambda: self.address_text("127.0"))
        self.seat.key("Down")
        self.wait(self.page_address)
        self.seat.key("Up")
        self.wait(lambda: self.address_text("127.0"))
        self.seat.key("Up")
        return self.wait(lambda: self.address_text(self.base.removeprefix("http://") + "/"))

    def page_address(self):
        text = re.sub(r"\s+", "", ocr(self.snapshot(), ADDRESS_REGION, psm=7))
        base = self.base.removeprefix("http://")
        return (re.fullmatch(re.escape(base) + r"/[\w-]+\.html", text) is not None,
                f"expected a page of {base}; address OCR: {text!r}")

    def selected_page_replaces_text(self):
        self.type_address("alpha")
        self.wait(lambda: self.address_text("alpha"))
        self.seat.key("Down")
        self.wait(lambda: self.address_text(self.fixture_url("alpha")))
        self.seat.key("Escape")
        self.wait(lambda: self.address_text("alpha"))
        self.type_address("alpha")
        return self.history_selection("alpha", "Down")

    def typing_replaces_completion(self):
        self.seat.type(".0")
        self.wait(lambda: self.address_text(self.base.removeprefix("http://") + "/"))
        return self.location(self.base + "/", lambda: self.seat.key("Return"))

    def backspace_rejects_completion(self):
        self.type_address("127")
        self.wait(lambda: self.address_text(self.base.removeprefix("http://") + "/"))
        self.seat.key("BackSpace")
        self.wait(lambda: self.address_text("127"))
        return self.location("https://search.brave.com/search?q=127",
                             lambda: self.seat.key("Return"))

    def revert(self):
        self.visit("reload")
        self.type_address("g not the page")
        self.wait(lambda: self.suggestion_text("google search: not the page"))
        self.seat.key("Escape")
        self.seat.key("Escape")
        target = self.fixture_url("reload").removeprefix("http://")

        def probe():
            image = self.snapshot()
            address = re.sub(r"\s+", "", ocr(image, ADDRESS_REGION, psm=7))
            suggestions = ocr(image, SEARCH_ROW, psm=7)
            return (target in address and "google search" not in suggestions,
                    f"expected {target}; address OCR: {address!r}; dropdown OCR: {suggestions!r}")

        return self.wait(probe)

    def unmatched_command(self):
        self.visit("alpha")
        self.page_heading("alpha fixture")
        self.type_address("= missing fixture panel")
        self.wait(
            lambda: (
                "missing fixture panel" in ocr(self.snapshot(), ADDRESS_REGION, psm=7),
                "unmatched command text did not appear in the address field",
            )
        )
        offset = len(self.log())
        self.seat.key("Return")
        self.seat.key("Escape")
        self.seat.key("Escape")
        self.page_heading("alpha fixture")
        # A successful second navigation bounds the observation window and
        # confirms this address field still accepts Enter.
        self.visit("beta")
        self.page_heading("beta fixture")
        targets = re.findall(r'Uri \{ tab: \d+, uri: "([^"]+)" \}', self.log()[offset:])
        if set(targets) != {self.fixture_url("beta")}:
            raise AssertionError(
                f"unexpected navigation after unmatched command: {targets}"
            )
        return f"Alpha stayed visible; the only navigation was to {targets[-1]}"

    def suggestion_text(self, expected):
        text = ocr(self.snapshot(), SEARCH_ROW, psm=7)
        return expected in text, f"expected {expected!r}; OCR: {text!r}"

    def reopen_in_container(self):
        self.reload("reopen")  # The old WebView has session storage and shows LOAD COUNT 2.
        tab = self.wait(self.latest_reopen_tab)
        self.type_address("= qa seat work")
        self.wait(lambda: self.suggestion_text("reopen tab in container: seat work"))
        offset = len(self.log())
        self.seat.key("Return")
        expected = f'ContainerChanged {{ tab: {tab}, container: Some("seat-work") }}'
        self.wait(lambda: (expected in self.log()[offset:], expected))
        fresh = self.page_heading("load count 1")
        return f"{expected}; new WebView renders {fresh}"

    def latest_reopen_tab(self):
        matches = re.findall(r'Title \{ tab: (\d+), title: "Reopen Fixture" \}', self.log())
        return (True, matches[-1]) if matches else (False, "no Reopen Fixture title event")

    def run(self, finishing, stopping):
        self.check("fresh-tab-buttons-disabled", lambda: self.nav_buttons(False, False))
        self.check("two-pages-enable-back", self.two_pages)
        self.check("back-button-enables-forward", lambda: self.travel(
            "alpha", lambda: self.seat.click(*BACK), False, True))
        self.check("forward-button", lambda: self.travel(
            "beta", lambda: self.seat.click(*FORWARD), True, False))
        self.check("alt-left", lambda: self.travel(
            "alpha", lambda: self.seat.key("Left", ("alt",)), False, True))
        self.check("alt-right", lambda: self.travel(
            "beta", lambda: self.seat.key("Right", ("alt",)), True, False))
        self.check("reload-button", self.reload)
        self.check(
            "reload-icon-becomes-stop",
            lambda: self.reload_icon_becomes_stop(finishing, stopping),
        )
        self.check("history-alpha-suggestion", lambda: self.history_suggestions("alpha"))
        self.check("history-down-enter", lambda: self.history_selection("alpha", "Down"))
        self.check("history-beta-suggestion", lambda: self.history_suggestions("beta"))
        self.check("history-up-enter", lambda: self.history_selection("beta", "Up"))
        self.check("host-completes-in-field", self.completion)
        self.check("suggestion-favicons", self.suggestion_favicons)
        self.check("completion-follows-selection", self.completion_follows_selection)
        self.check("typing-replaces-completion", self.typing_replaces_completion)
        self.check("backspace-rejects-completion", self.backspace_rejects_completion)
        self.check("selected-page-replaces-text", self.selected_page_replaces_text)
        self.check("escape-reverts-address", self.revert)
        self.check("unmatched-command-does-not-navigate", self.unmatched_command)
        self.check("reopen-container-keeps-tab-id", self.reopen_in_container)
        for name, text, url in [
            ("amazon-shortcut", "a lamp", "https://www.amazon.com/s?k=lamp"),
            ("google-shortcut", "g rust", "https://www.google.com/search?q=rust"),
            ("brave-default", "rust traits", "https://search.brave.com/search?q=rust%20traits"),
            ("https-default", "example.com", "https://example.com"),
            ("local-hostname", "tasks.localdomain", "https://tasks.localdomain"),
            ("localhost-case", "LOCALHOST:8443/Catalog", "https://localhost:8443/Catalog"),
            ("ipv6-loopback", "[::1]:8443/catalog", "https://[::1]:8443/catalog"),
            ("data-address", "data:text/plain,hello", "data:text/plain,hello"),
        ]:
            self.check(name, lambda: self.location(url, lambda: self.navigate(text)))
        return self.results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT_DIR must be empty to isolate history and preferences")
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text('"omnibox.reopen_in_container_prefix" = "qa"\n')
    (config / "containers.toml").write_text('[[container]]\nid="seat-work"\nname="Seat Work"\ncolor="blue"\nicon="fingerprint"\n')
    finishing, stopping = DelayedPage("finish"), DelayedPage("stop")
    with tempfile.TemporaryDirectory(prefix="toolbar-fixtures-") as directory:
        fixtures(Path(directory))
        with toolbar_server(Path(directory), finishing, stopping) as base:
            with Seat(
                [args.binary], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0
            ) as seat:
                seat.wait_for_window("browser")
                results = ToolbarCheck(seat, base).run(finishing, stopping)
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    counts = {
        status: sum(r["status"] == status for r in results)
        for status in ("PASS", "FAIL", "SKIP")
    }
    print(f"{counts['PASS']} passed, {counts['FAIL']} failed, {counts['SKIP']} skipped")
    raise SystemExit(1 if counts["FAIL"] else 0)


if __name__ == "__main__":
    main()
