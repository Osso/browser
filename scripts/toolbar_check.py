"""Exercise the address toolbar in an isolated, scale-1 Wayland seat.

Build: cargo build --release --bins && cargo build --bins --examples
Run: python scripts/toolbar_check.py OUT_DIR [--binary PATH]
Use a fresh OUT_DIR for each run. Screenshots, log and results stay there.
"""

import argparse
import io
import json
import re
import subprocess
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageOps

from layout import (ROOT, BACK, FORWARD, RELOAD, ADDRESS_REGION, SEARCH_ROW,
                    HISTORY_ROW, SIDEBAR_EMPTY, page_crop)
from seat import Seat, serve_fixtures

PAGE_HEADING = page_crop(2, 5, 540, 100)


def ocr(image: Path, bounds, psm=6):
    with Image.open(image) as source:
        crop = ImageOps.autocontrast(source.crop(bounds).convert("L"))
    crop = crop.resize((crop.width * 2, crop.height * 2))
    data = io.BytesIO()
    crop.save(data, format="PNG")
    return subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", str(psm)],
        input=data.getvalue(), capture_output=True, check=True,
    ).stdout.decode().lower().strip()


def icon_brightness(image: Path, center):
    x, y = center
    with Image.open(image) as source:
        return source.crop((x - 9, y - 9, x + 9, y + 9)).convert("L").getextrema()[1]


def fixtures(directory: Path):
    for name, title in [("alpha", "Alpha Fixture"), ("beta", "Beta Fixture")]:
        (directory / f"toolbar-{name}.html").write_text(
            f"<!doctype html><title>{title}</title><h1>{title.upper()}</h1>"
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

    def skip(self, name, reason):
        self.results.append({"check": name, "status": "SKIP", "seen": reason})
        print(f"SKIP {name}: {reason}", flush=True)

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
            text = ocr(self.snapshot(), HISTORY_ROW, psm=7)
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

    def run(self):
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
        self.skip("reload-icon-becomes-stop", "seat.serve_fixtures has no delayed endpoint")
        self.check("history-alpha-suggestion", lambda: self.history_suggestions("alpha"))
        self.check("history-down-enter", lambda: self.history_selection("alpha", "Down"))
        self.check("history-beta-suggestion", lambda: self.history_suggestions("beta"))
        self.check("history-up-enter", lambda: self.history_selection("beta", "Up"))
        self.check("escape-reverts-address", self.revert)
        self.check("reopen-container-keeps-tab-id", self.reopen_in_container)
        for name, text, url in [
            ("amazon-shortcut", "a lamp", "https://www.amazon.com/s?k=lamp"),
            ("google-shortcut", "g rust", "https://www.google.com/search?q=rust"),
            ("brave-default", "rust traits", "https://search.brave.com/search?q=rust%20traits"),
            ("https-default", "example.com", "https://example.com"),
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
    with tempfile.TemporaryDirectory(prefix="toolbar-fixtures-") as directory:
        fixtures(Path(directory))
        server = serve_fixtures(Path(directory))
        base = f"http://127.0.0.1:{server.server_address[1]}"
        try:
            with Seat([args.binary], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0) as seat:
                seat.wait_for_window("browser")
                results = ToolbarCheck(seat, base).run()
        finally:
            server.shutdown()
            server.server_close()
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    counts = {status: sum(r["status"] == status for r in results) for status in ("PASS", "FAIL", "SKIP")}
    print(f"{counts['PASS']} passed, {counts['FAIL']} failed, {counts['SKIP']} skipped")
    raise SystemExit(1 if counts["FAIL"] else 0)


if __name__ == "__main__":
    main()
