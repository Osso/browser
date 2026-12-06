"""Check maintained domain-specific cosmetic rules in a real WPE WebView.

Run: python scripts/cosmetic_rules_check.py /tmp/NEW-OUTPUT [--binary PATH]
Requires a built browser, debug vpointer, bwrap and the private seat tools.
A loopback-only network namespace and a disposable container proxy serve the
same local fixture at each hostname. No requests are forwarded to the internet.
"""

import argparse
import json
import socket
import subprocess
import sys
import time
from itertools import batched, groupby
from pathlib import Path
from urllib.parse import urlsplit

from layout import ROOT, page_point
from links_check import navigate
from PIL import Image
from seat import RangeHandler, Seat, is_unused_tmp_directory, serve_fixtures

REDDIT = "www.reddit.com"
APEX = "reddit.com:8080"
FILTERED = (REDDIT, APEX)
CONTROL = "www.reddit.com.invalid"
SUFFIX_CONTROL = "notreddit.com"  # Ends in reddit.com, but not at a label boundary.
PATH = "/cosmetic-rules.html"
AD_IMAGE = "/cosmetic-ad-image.png"
FRAME = "/cosmetic-frame.html"
COLORS = {
    "reddit": "314b85",
    "control": "553b91",
    "insert": "347265",
    "inserted": "735123",
    "initial-ad": "b82d61",
    "dynamic-ad": "a23b20",
    "metadata-post": "806131",
    "first-post": "246da5",
    "second-post": "287a39",
    "footer": "43556a",
}
LABELS = {bytes.fromhex(value): label for label, value in COLORS.items()}


class FixtureProxy(RangeHandler):
    def do_GET(self):
        url = urlsplit(self.path)
        # WebKit forwards userinfo in the proxied URL but not in the Host header.
        netloc = url.netloc.rpartition("@")[2]
        if (
            url.scheme != "http"
            or netloc not in (*FILTERED, CONTROL, SUFFIX_CONTROL)
            or url.path not in (PATH, AD_IMAGE, FRAME)
            or self.headers.get("Host") != netloc
        ):
            self.send_error(404)
            return
        image = url.path == AD_IMAGE
        if url.path == FRAME:
            child_host = CONTROL if netloc == REDDIT else REDDIT
            body = (
                '<!doctype html><body style="margin:0">'
                f'<iframe style="display:block;width:100%;height:540px;border:0" src="http://{child_host}{PATH}"></iframe>'
            ).encode()
        else:
            body = (
                Path(self.directory)
                / ("favicon.png" if image else "cosmetic-rules.html")
            ).read_bytes()
        self.server.requests.append(self.path)
        self.send_response(200)
        self.send_header(
            "Content-Type", "image/png" if image else "text/html; charset=utf-8"
        )
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)


def profile(out, port):
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(f'''[[container]]
id = "fixture"
name = "Fixture"
color = "blue"
icon = "fingerprint"
sites = ["reddit.com", "{CONTROL}", "{SUFFIX_CONTROL}"]
proxy = "http://127.0.0.1:{port}"
''')
    (config / "prefs.toml").write_text('"session.restore" = false\n')
    home = out / "home"
    home.mkdir()
    return {"HOME": str(home), "RUST_LOG": "browser=debug,warn"}


def expected_layout(host, dynamic):
    rows = [("reddit" if host in FILTERED else "control", 48)]
    rows.append(("inserted" if dynamic else "insert", 48))
    if host not in FILTERED:
        rows.append(("initial-ad", 64))
    rows.append(("first-post", 64))
    if not dynamic or host not in FILTERED:
        rows.append(("metadata-post", 64))
    if host not in FILTERED and dynamic:
        rows.append(("dynamic-ad", 64))
    return rows + [("second-post", 64), ("footer", 48)]


def rendered_layout(image, host):
    # Sample an uninterrupted vertical line left of the fixture text. Keeping
    # unknown colors between header and footer also detects reserved blank space.
    x, top = page_point(40, 0)
    with Image.open(image) as screenshot:
        column = screenshot.convert("RGB").crop((x, top, x + 1, top + 500))
        runs = [
            (LABELS.get(bytes(rgb), bytes(rgb).hex()), len(list(group)))
            for rgb, group in groupby(batched(column.tobytes(), 3))
        ]
    header = "reddit" if host in FILTERED else "control"
    start = next((i for i, (label, _) in enumerate(runs) if label == header), None)
    if start is None:
        return []
    end = next((i for i in range(start, len(runs)) if runs[i][0] == "footer"), None)
    return runs[start : end + 1] if end is not None else runs[start:]


def check_phase(seat, host, dynamic, prefix=""):
    label = f"{prefix}{'reddit' if host in FILTERED else 'control'}-{'dynamic' if dynamic else 'initial'}"
    expected = expected_layout(host, dynamic)
    deadline = time.monotonic() + 8
    matches = 0
    while True:
        image = seat.screenshot(label)
        actual = rendered_layout(image, host)
        matches = matches + 1 if actual == expected else 0
        if matches >= 2 or time.monotonic() >= deadline:
            break
        time.sleep(0.3)
    result = {
        "case": label,
        "expected": expected,
        "actual": actual,
        "passed": matches >= 2,
    }
    print(f"{'PASS' if result['passed'] else 'FAIL'} {label}: {actual}", flush=True)
    return result


def check_host(seat, server, host, prefix=""):
    url = f"http://{host}{PATH}"
    navigate(seat, url)
    initial = check_phase(seat, host, False, prefix)
    assert url in server.requests, f"fixture proxy did not serve {url}"
    # Insert the second ad with a physical click, rather than a page reload.
    # The control's new color proves the insertion handler ran.
    seat.click(*page_point(160, 96))
    seat.move(1200, 670)
    dynamic = check_phase(seat, host, True, prefix)
    image_url = f"http://{host}{AD_IMAGE}"
    requested = image_url in server.requests
    print(
        f"{'PASS' if requested else 'FAIL'} promoted-card image request: {image_url}",
        flush=True,
    )
    return [
        initial,
        dynamic,
        {"case": "ad-image-request", "url": image_url, "passed": requested},
    ]


def run_suite(binary, out):
    results = []
    with serve_fixtures(handler=FixtureProxy) as server:
        server.requests = []
        try:
            with Seat(
                [str(binary)], out, env=profile(out, server.server_port), scale=1
            ) as seat:
                seat.wait_for_window("browser")
                for host in (REDDIT, CONTROL):
                    results.extend(check_host(seat, server, host))
                results.extend(
                    check_host(seat, server, SUFFIX_CONTROL, prefix="suffix-")
                )
                results.extend(check_host(seat, server, APEX, prefix="apex-port-"))
                # Frame URLs keep userinfo, so the host rules must still apply.
                userinfo_url = f"http://user@{REDDIT}{PATH}"
                navigate(seat, userinfo_url)
                results.append(check_phase(seat, REDDIT, False, prefix="userinfo-"))
                if userinfo_url not in server.requests:
                    raise AssertionError(f"fixture proxy did not serve {userinfo_url}")
                for parent, child in ((CONTROL, REDDIT), (REDDIT, CONTROL)):
                    offset = len(server.requests)
                    navigate(seat, f"http://{parent}{FRAME}")
                    results.append(check_phase(seat, child, False, prefix="iframe-"))
                    if f"http://{child}{PATH}" not in server.requests[offset:]:
                        raise AssertionError(
                            f"missing fresh iframe request for {child} under {parent}"
                        )
        finally:
            (out / "requests.json").write_text(json.dumps(server.requests, indent=2))
            (out / "results.json").write_text(json.dumps(results, indent=2))
    return 0 if all(result["passed"] for result in results) else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument("--inside-netns", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    out = args.out.resolve()
    if not is_unused_tmp_directory(out):
        parser.error("out must be a writable new or empty directory under /tmp")
    binary = args.binary.resolve()
    if args.inside_netns:
        if {name for _, name in socket.if_nameindex()} != {"lo"}:
            parser.error("fixture must run in a loopback-only network namespace")
        return run_suite(binary, out)
    return subprocess.run(
        [
            "bwrap",
            "--ro-bind",
            "/",
            "/",
            "--dev-bind",
            "/dev",
            "/dev",
            "--bind",
            "/tmp",
            "/tmp",
            "--proc",
            "/proc",
            "--unshare-net",
            "--die-with-parent",
            "--unsetenv",
            "WAYLAND_SOCKET",
            "--",
            sys.executable,
            str(Path(__file__).resolve()),
            str(out),
            "--binary",
            str(binary),
            "--inside-netns",
        ],
        check=False,
        timeout=120,
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
