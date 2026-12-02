"""Check site information with a private Wayland seat and loopback-only network.

Run: python scripts/site_connection_check.py /tmp/NEW-OUTPUT --binary target/debug/browser
Requires a built browser and vpointer, bwrap, OpenSSL and the normal seat tools.
The test CA is trusted only inside this test's mount namespace.
"""

import argparse
import functools
import io
import json
import ssl
import sys
import tempfile
from contextlib import ExitStack, contextmanager
from http.server import ThreadingHTTPServer
from pathlib import Path
import subprocess
from threading import Event, Thread

from PIL import Image

from layout import (
    ADDRESS_LEFT,
    ADDRESS_REGION,
    ROOT,
    STYLE,
    TOOLBAR_CENTER_Y,
    TOOLBAR_HEIGHT,
    page_crop,
    seat_px,
)
from seat import RangeHandler, Seat
from toolbar_check import ToolbarCheck, ocr

TITLE = "site information"
VERIFIED = "webkit verified the main page certificate"
REJECTED = "webkit did not verify the site certificate"
HTTP = "http connection is not encrypted"
UNAVAILABLE = "connection information is unavailable"
INTERNAL = "this page does not use a site connection"
BUTTON = (
    ADDRESS_LEFT + STYLE["ADDRESS_PADDING"] + STYLE["ADDRESS_ICON"] // 2,
    TOOLBAR_CENTER_Y,
)
POPUP_X = ADDRESS_LEFT + STYLE["ADDRESS_PADDING"]
POPUP = (
    POPUP_X + seat_px(8),
    TOOLBAR_HEIGHT + seat_px(10),
    POPUP_X + seat_px(330),
    TOOLBAR_HEIGHT + seat_px(420),
)


def make_certificate(directory):
    def openssl(*args):
        subprocess.run(
            ["openssl", *args],
            cwd=directory,
            check=True,
            timeout=15,
            capture_output=True,
        )

    anchors = directory / "anchors"
    anchors.mkdir()
    openssl(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "2",
        "-subj",
        "/CN=Private Seat CA",
        "-keyout",
        "root.key",
        "-out",
        "anchors/root.pem",
    )
    for name, hostname in [
        ("valid", "localhost"),
        ("wrong-host", "wrong.localhost"),
    ]:
        openssl(
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            f"/CN={hostname}",
            "-keyout",
            f"{name}.key",
            "-out",
            f"{name}.csr",
        )
        (directory / "site.ext").write_text(
            f"subjectAltName=DNS:{hostname}\nextendedKeyUsage=serverAuth\n"
        )
        openssl(
            "x509",
            "-req",
            "-in",
            f"{name}.csr",
            "-CA",
            "anchors/root.pem",
            "-CAkey",
            "root.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            "site.ext",
            "-out",
            f"{name}.pem",
        )
    openssl(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "2",
        "-subj",
        "/CN=Untrusted Session Fixture CA",
        "-keyout",
        "untrusted-root.key",
        "-out",
        "untrusted-root.pem",
    )
    for name in ("trust-first", "trust-replacement"):
        openssl(
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            "/CN=localhost",
            "-keyout",
            f"{name}.key",
            "-out",
            f"{name}.csr",
        )
        (directory / "site.ext").write_text(
            "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n"
        )
        openssl(
            "x509",
            "-req",
            "-in",
            f"{name}.csr",
            "-CA",
            "untrusted-root.pem",
            "-CAkey",
            "untrusted-root.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            "site.ext",
            "-out",
            f"{name}.pem",
        )
    return anchors


@contextmanager
def serve_page(directory, *, redirect_to=None, cert=None):
    received = Event()
    release = Event()

    class Handler(RangeHandler):
        def do_GET(self):
            if self.path == "/redirect":
                self.send_response(302)
                self.send_header("Location", redirect_to)
                self.end_headers()
                return
            if self.path == "/pending":
                received.set()
                if not release.wait(25):
                    return
            if self.path == "/rejected":
                received.set()
            label = "TLS READY" if cert else "HTTP READY"
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(f"<title>{label}</title><h1>{label}</h1>".encode())

    factory = functools.partial(Handler, directory=str(directory))
    with ThreadingHTTPServer(("127.0.0.1", 0), factory) as server:
        if cert:
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(
                directory / f"{cert}.pem", directory / f"{cert}.key"
            )
            server.socket = context.wrap_socket(server.socket, server_side=True)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server.server_port, received, release
        finally:
            release.set()
            server.shutdown()


class SiteCheck(ToolbarCheck):
    def popup(self, *expected, absent=()):
        def probe():
            text = ocr(self.snapshot(), POPUP, psm=11)
            return (
                all(value in text for value in expected)
                and not any(value in text for value in absent),
                text,
            )

        return self.wait(probe)

    def click_site(self):
        self.seat.click(*BUTTON)

    def navigate_to(self, url, heading):
        self.location(url, lambda: self.navigate(url))
        self.page_heading(heading)

    def certificate(self, https, http):
        self.navigate_to(https, "tls ready")
        self.type_address(http)

        def editor_contains_http():
            text = ocr(self.snapshot(), ADDRESS_REGION, psm=7)
            return "http://localhost" in text, text

        self.wait(editor_contains_http)
        self.seat.screenshot("unsubmitted-http-address")
        self.click_site()
        return self.popup(
            TITLE,
            VERIFIED,
            "hostname",
            "localhost",
            "subject",
            "cn=localhost",
            "issuer",
            "private seat ca",
            "valid from",
            "valid until",
            "utc",
        )

    def keyboard(self):
        self.seat.key("Escape")
        self.popup(absent=(TITLE,))
        self.seat.key("l", ("ctrl",))
        self.seat.key("Tab", ("shift",))
        self.seat.key("space")
        self.popup(TITLE, VERIFIED)
        self.seat.key("Escape")
        self.popup(absent=(TITLE,))
        self.seat.screenshot("site-info-keyboard-focus")
        self.seat.key("Return")
        return self.popup(TITLE, VERIFIED)

    def pending(self, url, received, release):
        self.seat.key("Escape")
        self.navigate(url)
        if not received.wait(12):
            raise AssertionError("The pending HTTP request did not reach the fixture")
        self.click_site()
        text = self.popup(
            TITLE, UNAVAILABLE, absent=("private seat ca", VERIFIED, HTTP)
        )
        release.set()
        self.page_heading("http ready")
        return text

    def plain_http(self):
        self.popup(absent=(TITLE,))
        self.click_site()
        return self.popup(TITLE, HTTP, "localhost", absent=("issuer", VERIFIED))

    def redirect(self, url):
        self.seat.key("Escape")
        self.navigate(url)
        self.page_heading("tls ready")
        self.click_site()
        return self.popup(TITLE, VERIFIED, "localhost", absent=("127.0.0.1", HTTP))

    def back_and_forward(self):
        self.seat.key("Escape")
        self.seat.key("Left", ("alt",))
        self.page_heading("http ready")
        self.click_site()
        self.popup(TITLE, HTTP, absent=(VERIFIED, "private seat ca"))
        self.seat.screenshot("back-to-http")
        self.seat.key("Escape")
        self.seat.key("Right", ("alt",))
        self.page_heading("tls ready")
        self.click_site()
        return self.popup(TITLE, VERIFIED)

    def tabs(self):
        self.seat.key("t", ("ctrl",))
        self.navigate("about:config")
        self.click_site()
        self.popup(TITLE, INTERNAL, absent=(VERIFIED, "private seat ca"))
        self.seat.screenshot("internal-page-site-information")
        self.seat.key("Tab", ("ctrl", "shift"))
        self.page_heading("tls ready")
        self.popup(absent=(TITLE,))
        self.click_site()
        return self.popup(TITLE, VERIFIED, "localhost")

    def click_trust_action(self):
        def action_visible():
            image = self.snapshot()
            text = ocr(image, POPUP, psm=11)
            return "trust this certificate" in text, image

        image = self.wait(action_visible)
        text = ocr(image, POPUP, psm=11)
        data = io.BytesIO()
        with Image.open(image) as screenshot:
            screenshot.crop(POPUP).save(data, format="PNG")
        rows = (
            subprocess.run(
                ["tesseract", "stdin", "stdout", "tsv"],
                input=data.getvalue(),
                capture_output=True,
                check=True,
                timeout=5,
            )
            .stdout.decode()
            .splitlines()
        )
        lines = {}
        for row in rows[1:]:
            fields = row.split("\t")
            if len(fields) == 12 and fields[0] == "5":
                lines.setdefault(tuple(fields[2:5]), []).append(fields)
        action = next(
            (
                fields
                for fields in lines.values()
                if [word[11].casefold() for word in fields]
                == ["trust", "this", "certificate"]
            ),
            None,
        )
        if action is None:
            raise AssertionError(
                "Could not read the complete certificate trust action on one line"
            )
        top = int(action[0][7])
        height = int(action[0][9])
        center_y = POPUP[1] + top + height // 2
        with Image.open(image).convert("RGB") as screenshot:
            button_sample = screenshot.getpixel((POPUP[0] + 24, center_y))
            panel_sample = screenshot.getpixel((POPUP[0] + 8, center_y))
        if sum(abs(a - b) for a, b in zip(button_sample, panel_sample)) < 24:
            raise AssertionError(
                "Certificate trust action does not have a filled background"
            )
        self.seat.click(POPUP[0] + (POPUP[2] - POPUP[0]) // 2, center_y)
        return text

    def approve_certificate(self, first_url, first_request):
        self.location(first_url, lambda: self.navigate(first_url))
        self.tls_error_page()
        self.click_site()
        self.popup(TITLE, REJECTED, "hostname", "localhost", "sha-256", "fingerprint")
        if first_request.is_set():
            raise AssertionError("The untrusted certificate reached the HTTP handler")

        self.click_trust_action()
        self.page_heading("tls ready")
        if not first_request.wait(5):
            raise AssertionError("Trust gesture did not retry the rejected request")

    def verify_trust_after_restart(
        self,
        first_url,
        first_request,
        other_host_url,
        other_host_request,
        replacement_url,
        replacement_request,
    ):
        first_request.clear()
        self.location(first_url, lambda: self.navigate(first_url))
        self.page_heading("tls ready")
        if not first_request.wait(5):
            raise AssertionError(
                "Approved certificate was rejected after browser restart"
            )

        self.seat.key("Escape")
        self.location(other_host_url, lambda: self.navigate(other_host_url))
        self.tls_error_page()
        self.click_site()
        self.popup(TITLE, REJECTED)
        if other_host_request.is_set():
            raise AssertionError("The certificate was trusted for a different hostname")

        self.seat.key("Escape")
        self.location(replacement_url, lambda: self.navigate(replacement_url))
        self.tls_error_page()
        self.click_site()
        text = self.popup(
            TITLE, REJECTED, "hostname", "localhost", "sha-256", "fingerprint"
        )
        if replacement_request.is_set():
            raise AssertionError(
                "A replacement certificate was trusted without a new gesture"
            )
        return text

    def tls_error_page(self):
        required = ("this connection is not private", "site information", "address bar")

        def readable_page():
            text = ocr(self.snapshot(), page_crop(2, 5, 900, 400), psm=6)
            return all(phrase in text for phrase in required), text

        text = self.wait(readable_page)
        return text

    def rejected(self, url, received):
        self.seat.key("Escape")
        self.location(url, lambda: self.navigate(url))
        self.tls_error_page()
        self.seat.screenshot("webkit-certificate-error")
        self.click_site()
        text = self.popup(
            TITLE, REJECTED, "cn=wrong.localhost", "private seat ca", absent=(VERIFIED,)
        )
        if received.is_set():
            raise AssertionError(
                "The wrong-host certificate must not reach the HTTP handler"
            )
        return text


def run_trust_rotation(binary, out, directory):
    out.mkdir(parents=True, exist_ok=True)
    with ExitStack() as stack:
        first_port, first_request, _ = stack.enter_context(
            serve_page(directory, cert="trust-first")
        )
        other_host_port, other_host_request, _ = stack.enter_context(
            serve_page(directory, cert="trust-first")
        )
        replacement_port, replacement_request, _ = stack.enter_context(
            serve_page(directory, cert="trust-replacement")
        )
        profile = out / "profile"
        profile.mkdir()
        env = {
            "HOME": str(profile),
            "XDG_CONFIG_HOME": str(profile / "config"),
            "XDG_DATA_HOME": str(profile / "data"),
            "XDG_CACHE_HOME": str(profile / "cache"),
            "XDG_STATE_HOME": str(profile / "state"),
            "RUST_LOG": "browser=debug,warn",
        }
        urls = (
            f"https://localhost:{first_port}/rejected",
            f"https://127.0.0.1:{other_host_port}/rejected",
            f"https://localhost:{replacement_port}/rejected",
        )
        with Seat([str(binary)], out / "01-approve", env=env, scale=1.0) as seat:
            seat.wait_for_window("browser")
            check = SiteCheck(seat, "")
            check.check(
                "trust-approval",
                lambda: check.approve_certificate(urls[0], first_request),
            )

        with Seat([str(binary)], out / "02-restart", env=env, scale=1.0) as seat:
            seat.wait_for_window("browser")
            check.seat = seat
            check.log_path = seat.out / "app.log"
            check.check(
                "trust-persists-and-stays-bound",
                lambda: check.verify_trust_after_restart(
                    urls[0],
                    first_request,
                    urls[1],
                    other_host_request,
                    urls[2],
                    replacement_request,
                ),
            )
    (out / "results.json").write_text(json.dumps(check.results, indent=2) + "\n")
    return all(result["status"] == "PASS" for result in check.results)


def run_suite(binary, out, directory):
    with ExitStack() as stack:
        tls_port, _, _ = stack.enter_context(serve_page(directory, cert="trust-first"))
        https = f"https://localhost:{tls_port}/"
        wrong_port, rejected, _ = stack.enter_context(
            serve_page(directory, cert="wrong-host")
        )
        port, received, release = stack.enter_context(
            serve_page(directory, redirect_to=https)
        )
        http = f"http://localhost:{port}"
        seat = stack.enter_context(
            Seat([str(binary)], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0)
        )
        seat.wait_for_window("browser")
        check = SiteCheck(seat, http)
        check.check(
            "certificate-not-typed-address", lambda: check.certificate(https, http)
        )
        check.check("escape-space-enter", check.keyboard)
        check.check(
            "pending-clears-certificate",
            lambda: check.pending(http + "/pending", received, release),
        )
        check.check("unencrypted-http", check.plain_http)
        check.check(
            "redirect-final-origin",
            lambda: check.redirect(f"http://127.0.0.1:{port}/redirect"),
        )
        check.check("keyboard-back-and-forward", check.back_and_forward)
        check.check("internal-and-tab-switch", check.tabs)
        check.check(
            "hostname-error-stays-rejected",
            lambda: check.rejected(
                f"https://localhost:{wrong_port}/rejected", rejected
            ),
        )
    trust_passed = run_trust_rotation(binary, out / "trust-rotation", directory)
    check.results.append(
        {
            "check": "trust-persists-and-stays-bound-after-restart",
            "status": "PASS" if trust_passed else "FAIL",
            "seen": "see trust-rotation/results.json",
        }
    )
    (out / "results.json").write_text(json.dumps(check.results, indent=2) + "\n")
    return all(result["status"] == "PASS" for result in check.results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--fixture-directory", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--trust-rotation-only", action="store_true")
    args = parser.parse_args()
    out = args.out.resolve()
    if not out.is_relative_to("/tmp") or (out.exists() and any(out.iterdir())):
        parser.error("out must be a new or empty path under /tmp")
    binary = args.binary.resolve()
    if args.fixture_directory:
        runner = run_trust_rotation if args.trust_rotation_only else run_suite
        return 0 if runner(binary, out, args.fixture_directory) else 1
    with tempfile.TemporaryDirectory(prefix="browser-site-fixture-", dir="/tmp") as tmp:
        directory = Path(tmp)
        anchors = make_certificate(directory)
        # Expose the generated CA only to the child seat, not to the host.
        bundle = Path("/etc/ssl/certs/ca-certificates.crt").resolve()
        command = [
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
            "--ro-bind",
            anchors,
            "/etc/ca-certificates/trust-source/anchors",
            "--ro-bind",
            anchors / "root.pem",
            bundle,
            "--setenv",
            "no_proxy",
            "localhost,127.0.0.1",
            "--setenv",
            "NO_PROXY",
            "localhost,127.0.0.1",
            "--",
            sys.executable,
            Path(__file__).resolve(),
            out,
            "--binary",
            binary,
            "--fixture-directory",
            directory,
        ]
        if args.trust_rotation_only:
            command.append("--trust-rotation-only")
        return subprocess.run(command, check=False, timeout=220).returncode


if __name__ == "__main__":
    sys.exit(main())
