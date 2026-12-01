"""Check site information with a private Wayland seat and loopback-only network.

Run: python scripts/site_connection_check.py /tmp/NEW-OUTPUT --binary target/debug/browser
Requires a built browser and vpointer, bwrap, OpenSSL and the normal seat tools.
The test CA is trusted only inside this test's mount namespace.
"""

import argparse
import functools
import json
import ssl
import sys
import tempfile
from contextlib import contextmanager
from http.server import ThreadingHTTPServer
from pathlib import Path
import subprocess
from threading import Event, Thread

from layout import ADDRESS_LEFT, ROOT, STYLE, TOOLBAR_CENTER_Y, TOOLBAR_HEIGHT, seat_px
from seat import RangeHandler, Seat
from toolbar_check import ToolbarCheck, ocr

TITLE = "site information"
VERIFIED = "webkit verified the main page certificate"
REJECTED = "webkit did not verify the site certificate"
HTTP = "http connection is not encrypted"
UNAVAILABLE = "connection information is unavailable"
INTERNAL = "this page does not use a site connection"
BUTTON = (ADDRESS_LEFT + STYLE["ADDRESS_PADDING"] + STYLE["ADDRESS_ICON"] // 2,
          TOOLBAR_CENTER_Y)
POPUP_X = ADDRESS_LEFT + STYLE["ADDRESS_PADDING"]
POPUP = (POPUP_X + seat_px(8), TOOLBAR_HEIGHT + seat_px(10),
         POPUP_X + seat_px(330), TOOLBAR_HEIGHT + seat_px(288))


def make_certificate(directory):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=directory, check=True, timeout=15,
                       capture_output=True)

    anchors = directory / "anchors"
    anchors.mkdir()
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            "-subj", "/CN=Private Seat CA", "-keyout", "root.key", "-out", "anchors/root.pem")
    openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
            "-keyout", "site.key", "-out", "site.csr")
    (directory / "site.ext").write_text("subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-in", "site.csr", "-CA", "anchors/root.pem", "-CAkey", "root.key",
            "-CAcreateserial", "-days", "1", "-extfile", "site.ext", "-out", "site.pem")
    return anchors


@contextmanager
def serve_page(directory, tls=None):
    received = Event()
    release = Event()

    class Handler(RangeHandler):
        def do_GET(self):
            if self.path == "/redirect":
                self.send_response(302)
                self.send_header("Location", tls)
                self.end_headers()
                return
            if self.path == "/pending":
                received.set()
                if not release.wait(25):
                    return
            label = "TLS READY" if tls is None else "HTTP READY"
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(f"<title>{label}</title><h1>{label}</h1>".encode())

    factory = functools.partial(Handler, directory=str(directory))
    with ThreadingHTTPServer(("127.0.0.1", 0), factory) as server:
        if tls is None:
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(directory / "site.pem", directory / "site.key")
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
            return (all(value in text for value in expected)
                    and not any(value in text for value in absent), text)
        return self.wait(probe)

    def click_site(self):
        self.seat.click(*BUTTON)

    def navigate_to(self, url, heading):
        self.location(url, lambda: self.navigate(url))
        self.page_heading(heading)

    def certificate(self, https, http):
        self.navigate_to(https, "tls ready")
        self.type_address(http)
        self.click_site()
        return self.popup(TITLE, VERIFIED, "hostname", "localhost", "subject", "cn=localhost",
                          "issuer", "private seat ca", "valid from", "valid until", "utc")

    def keyboard(self):
        self.seat.key("Escape")
        self.seat.key("l", ("ctrl",))
        self.seat.key("Tab", ("shift",))
        self.seat.screenshot("site-info-keyboard-focus")
        self.seat.key("space")
        self.popup(TITLE, VERIFIED)
        self.seat.key("Escape")
        self.popup(absent=(TITLE,))
        self.seat.key("Return")
        return self.popup(TITLE, VERIFIED)

    def pending(self, url, received, release):
        self.seat.key("Escape")
        self.navigate(url)
        if not received.wait(12):
            raise AssertionError("The pending HTTP request did not reach the fixture")
        self.click_site()
        text = self.popup(TITLE, UNAVAILABLE, absent=("private seat ca", VERIFIED, HTTP))
        release.set()
        self.page_heading("http ready")
        return text

    def plain_http(self):
        self.popup(absent=(TITLE,))
        self.click_site()
        return self.popup(TITLE, HTTP, "127.0.0.1", absent=("issuer", VERIFIED))

    def redirect(self, url):
        self.seat.key("Escape")
        self.navigate(url)
        self.page_heading("tls ready")
        self.click_site()
        return self.popup(TITLE, VERIFIED, "localhost", absent=("127.0.0.1", HTTP))

    def tabs(self):
        self.seat.key("t", ("ctrl",))
        self.navigate("about:config")
        self.click_site()
        self.popup(TITLE, INTERNAL, absent=(VERIFIED, "private seat ca"))
        self.seat.key("Tab", ("ctrl", "shift"))
        self.page_heading("tls ready")
        self.popup(absent=(TITLE,))
        self.click_site()
        return self.popup(TITLE, VERIFIED, "localhost")

    def rejected(self, url):
        self.seat.key("Escape")
        self.location(url, lambda: self.navigate(url))
        self.page_heading("unacceptable tls certificate")
        self.click_site()
        return self.popup(TITLE, REJECTED, "127.0.0.1", "private seat ca", absent=(VERIFIED,))


def run_suite(binary, out, directory):
    with serve_page(directory) as (port, _, _):
        https = f"https://localhost:{port}/"
        rejected = f"https://127.0.0.1:{port}/"
        with serve_page(directory, https) as (port, received, release):
            http = f"http://127.0.0.1:{port}"
            with Seat([str(binary)], out, env={"RUST_LOG": "browser=debug,warn"}, scale=1.0) as seat:
                seat.wait_for_window("browser")
                check = SiteCheck(seat, http)
                check.check("certificate-not-typed-address", lambda: check.certificate(https, http))
                check.check("escape-space-enter", check.keyboard)
                check.check("pending-clears-certificate", lambda: check.pending(http + "/pending", received, release))
                check.check("unencrypted-http", check.plain_http)
                check.check("redirect-final-origin", lambda: check.redirect(http + "/redirect"))
                check.check("internal-and-tab-switch", check.tabs)
                check.check("hostname-error-stays-rejected", lambda: check.rejected(rejected))
    (out / "results.json").write_text(json.dumps(check.results, indent=2) + "\n")
    return all(result["status"] == "PASS" for result in check.results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--fixture-directory", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    out = args.out.resolve()
    if not out.is_relative_to("/tmp") or (out.exists() and any(out.iterdir())):
        parser.error("out must be a new or empty path under /tmp")
    binary = args.binary.resolve()
    if args.fixture_directory:
        return 0 if run_suite(binary, out, args.fixture_directory) else 1
    with tempfile.TemporaryDirectory(prefix="browser-site-fixture-", dir="/tmp") as tmp:
        directory = Path(tmp)
        anchors = make_certificate(directory)
        # Expose the generated CA only to the child seat, not to the host.
        bundle = Path("/etc/ssl/certs/ca-certificates.crt").resolve()
        command = ["bwrap", "--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev", "--bind", "/tmp", "/tmp",
                   "--proc", "/proc", "--unshare-net", "--die-with-parent",
                   "--ro-bind", anchors, "/etc/ca-certificates/trust-source/anchors",
                   "--ro-bind", anchors / "root.pem", bundle,
                   "--setenv", "no_proxy", "localhost,127.0.0.1",
                   "--setenv", "NO_PROXY", "localhost,127.0.0.1", "--", sys.executable,
                   Path(__file__).resolve(), out, "--binary", binary, "--fixture-directory", directory]
        return subprocess.run(command, check=False, timeout=220).returncode


if __name__ == "__main__":
    sys.exit(main())
