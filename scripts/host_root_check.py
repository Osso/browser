"""Exercise per-host CA trust in a private Wayland seat with loopback-only TLS.

Run: python scripts/host_root_check.py /tmp/NEW-OUTPUT --binary target/release/browser
Requires the built browser, vpointer, bwrap, OpenSSL and the normal seat tools.
Only screenshots and logs survive the disposable profile and synthetic keys.
"""

import argparse
import json
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path

from layout import ROOT, seat_px
from private_windows_check import wait_closed, window_id
from seat import executable_path, is_unused_tmp_directory
from shared_certificates_check import page_text, start
from site_connection_check import POPUP, REJECTED, TITLE, make_certificate, serve_page
from tab_menu_check import text_positions
from windows_check import close, focus

def openssl(directory, *args):
    subprocess.run(
        ["openssl", *args], cwd=directory, check=True, timeout=15, capture_output=True
    )


def issue(directory, name, subject, signer, extensions):
    """Sign `name`.pem with the `signer` CA, like Caddy's local authority."""
    openssl(directory, "req", "-new", "-newkey", "rsa:2048", "-nodes",
            "-subj", f"/CN={subject}", "-keyout", f"{name}.key", "-out", f"{name}.csr")
    (directory / f"{name}.ext").write_text(extensions)
    openssl(directory, "x509", "-req", "-in", f"{name}.csr", "-CA", f"{signer}.pem",
            "-CAkey", f"{signer}.key", "-CAcreateserial", "-days", "1",
            "-extfile", f"{name}.ext", "-out", f"{name}.pem")


def make_caddy_chains(directory):
    """Leaves under an intermediate whose root the server never sends."""
    ca = "basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign\n"
    leaf = "subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n"
    for name in ("intermediate", "sibling"):
        issue(directory, name, f"Fixture {name}", "untrusted-root", ca)
    for name, signer in (("first", "intermediate"), ("renewal", "intermediate"),
                         ("other", "sibling")):
        issue(directory, f"leaf-{name}", "localhost", signer, leaf)
        chain = (directory / f"leaf-{name}.pem").read_bytes()
        chain += (directory / f"{signer}.pem").read_bytes()
        (directory / f"caddy-{name}.pem").write_bytes(chain)
        (directory / f"caddy-{name}.key").write_bytes(
            (directory / f"leaf-{name}.key").read_bytes()
        )


@contextmanager
def endpoint(directory, cert, host="localhost"):
    # New server, TLS context and request event for each navigation.
    with serve_page(directory, cert=cert) as (port, received, _):
        yield f"https://{host}:{port}/rejected", received


def require_blocked(received, stage):
    if received.is_set():
        raise AssertionError(f"{stage}: the HTTP handler received a request")


def expect_rejection(check, directory, stage, *, host="localhost", cert="caddy-renewal"):
    with endpoint(directory, cert, host) as (url, received):
        check.label = stage
        check.navigate(url)
        check.tls_error_page(url)
        require_blocked(received, stage)


def trust(check, directory, cert):
    with endpoint(directory, cert) as (url, received):
        check.location(url, lambda: check.navigate(url))
        check.tls_error_page(url)
        check.click_site()
        check.popup(TITLE, REJECTED, "localhost", "fingerprint")
        image = check.seat.screenshot("trust-popup")
        require_blocked(received, "before confirmation")
        # OCR misses dark text on the white button; its help text starts below it.
        left, top, right, _ = POPUP
        box = (left, top, right - left, seat_px(720) - top)
        ((x, y),) = text_positions(image, "Trusts", box, psm=6)
        check.seat.click(x + seat_px(20), y - seat_px(31))
        if not received.wait(10):
            raise AssertionError("Trust did not retry the original request")
        check.seat.screenshot("trusted")


def check_scope(check, directory):
    # A renewed leaf under the same intermediate loads without a new approval.
    with endpoint(directory, "caddy-renewal") as (url, received):
        check.location(url, lambda: check.navigate(url))
        if not received.wait(10):
            raise AssertionError("Renewed leaf did not reach HTTP after restart")
        check.seat.screenshot("renewal-accepted")
    expect_rejection(check, directory, "other-host", host="127.0.0.1")
    expect_rejection(check, directory, "sibling-intermediate", cert="caddy-other")
    expect_rejection(check, directory, "other-ca", cert="valid")

    check.seat.key("p", ("ctrl", "shift"))
    private = window_id(check, "New Tab", private=True)
    focus(check.seat, private)
    expect_rejection(check, directory, "private")
    close(check.seat, private)
    wait_closed(check, private)


def remove_root(check):
    check.navigate("about:certs")
    page_text(check, "Host CA root")
    page_text(check, "localhost")
    check.seat.screenshot("persisted-host-root")
    for action in ("Remove", "Confirm remove"):
        check.seat.click(*page_text(check, action))
    page_text(check, "No saved site certificate exceptions.")


def run_fixture(binary, out, directory):
    make_certificate(directory)
    make_caddy_chains(directory)
    profile = directory / "profile"
    profile.mkdir()
    with start(binary, out / "01-trust", profile) as check:
        trust(check, directory, "caddy-first")
    store = profile / "data/browser/certificate-approvals.json"
    saved = json.loads(store.read_text())
    intermediate = (directory / "intermediate.pem").read_text()
    assert saved == [{"host": "localhost", "root_pem": intermediate}], (
        f"Unexpected stored trust scope: {saved}"
    )
    with start(binary, out / "02-restart", profile) as check:
        check_scope(check, directory)
        remove_root(check)
    with start(binary, out / "03-removed", profile) as check:
        expect_rejection(check, directory, "removed")
    print("PASS one-click trust of the site CA, renewal, scope and removal")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--binary", type=executable_path, default=str(ROOT / "target/release/browser")
    )
    parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    out = args.out.resolve()
    if not is_unused_tmp_directory(out):
        parser.error("out must be a writable new or empty directory under /tmp")
    if args.worker:
        with tempfile.TemporaryDirectory(
            prefix="browser-host-root-", dir="/tmp"
        ) as tmp:
            run_fixture(args.binary, out, Path(tmp))
        return 0

    out.mkdir(parents=True, exist_ok=True)
    # Keep the profile and keys on a private tmpfs even on timeout. Only the
    # fresh evidence directory is writable outside the namespace.
    return subprocess.run(
        [
            "bwrap",
            "--ro-bind",
            "/",
            "/",
            "--dev-bind",
            "/dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--bind",
            out,
            out,
            "--ro-bind",
            ROOT / "scripts/fixtures/ipv4-localhost",
            "/etc/hosts",
            "--unshare-net",
            "--die-with-parent",
            "--setenv",
            "TMPDIR",
            "/tmp",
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
            args.binary,
            "--worker",
        ],
        timeout=240,
        check=False,
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
