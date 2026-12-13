"""Exercise per-host CA trust in a private Wayland seat with loopback-only TLS.

Run: python scripts/host_root_check.py /tmp/NEW-OUTPUT --binary target/release/browser
Requires the built browser, vpointer, bwrap, OpenSSL, Zenity and the normal seat tools.
Only screenshots and logs survive the disposable profile and synthetic keys.
"""

import argparse
import json
import re
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path

from ca_ui_check import certificate_fingerprint, wait_for_text
from layout import ROOT
from private_windows_check import wait_closed, window_id
from seat import executable_path, is_unused_tmp_directory
from shared_certificates_check import page_text, start
from site_connection_check import POPUP, REJECTED, TITLE, make_certificate, serve_page
from tab_menu_check import text_positions
from windows_check import close, focus

CONFIRM = "Trust root for this host"


@contextmanager
def endpoint(directory, cert, host="localhost"):
    # New server, TLS context and request event for each navigation.
    with serve_page(directory, cert=cert) as (port, received, _):
        yield f"https://{host}:{port}/rejected", received


def require_blocked(received, stage):
    if received.is_set():
        raise AssertionError(f"{stage}: the HTTP handler received a request")


def expect_rejection(
    check, directory, stage, *, host="localhost", cert="trust-replacement"
):
    with endpoint(directory, cert, host) as (url, received):
        check.label = stage
        check.navigate(url)
        check.tls_error_page(url)
        require_blocked(received, stage)


def open_review(check, url, fingerprint, *, select_file=None):
    check.location(url, lambda: check.navigate(url))
    check.tls_error_page(url)
    check.click_site()
    check.popup(TITLE, REJECTED, "localhost", "fingerprint")
    # The final word of the button includes an ellipsis. Match the full
    # heading in the resulting review rather than OCR punctuation.
    check.seat.click(*page_text(check, "Review CA"))
    if select_file is not None:
        wait_for_text(check.seat, "Choose a CA certificate")
        check.seat.key("l", ("ctrl",))
        check.seat.type(str(select_file))
        check.seat.key("Return")
        check.seat.wait_for_window("browser")
    text = check.popup(
        "review ca root",
        "hostname",
        "localhost",
        "cn=untrusted session fixture ca",
        "sha-256",
        "fingerprint",
    )
    # OCR can misread individual hex digits. Identify the actual root by a
    # contiguous 64-bit portion of its digest, not just the fingerprint label.
    digits = re.sub("[^a-f0-9]", "", text)
    if not any(fingerprint[i : i + 16] in digits for i in range(len(fingerprint) - 15)):
        raise AssertionError(
            f"Root SHA-256 {fingerprint} missing from review: {text!r}"
        )
    image = check.seat.screenshot("host-root-review")
    left, top, right, bottom = POPUP
    box = (left, top, right - left, bottom - top)
    (confirm,) = text_positions(image, CONFIRM, box, psm=6)
    return confirm


def approve(check, directory, fingerprint):
    with endpoint(directory, "trust-first") as (url, received):
        open_review(check, url, fingerprint)
        check.seat.click(*page_text(check, "Cancel"))
        check.popup(TITLE, REJECTED, "fingerprint")
        check.seat.key("Escape")
        check.navigate("about:certs")
        page_text(check, "No saved site certificate exceptions.")
        require_blocked(received, "cancel")

    confirm_root(check, directory, "trust-first", fingerprint)


def confirm_root(check, directory, cert, fingerprint, **options):
    with endpoint(directory, cert) as (url, received):
        confirm = open_review(check, url, fingerprint, **options)
        require_blocked(received, "before confirmation")
        check.seat.click(*confirm)
        check.page_heading("tls ready")
        if not received.wait(5):
            raise AssertionError("Confirmation did not retry the original request")
        check.seat.screenshot("host-root-approved")


def check_scope(check, directory):
    # No root in this chain. The replacement leaf has both localhost and
    # 127.0.0.1 in its SAN, so a name mismatch cannot explain the IP rejection.
    with endpoint(directory, "trust-replacement") as (url, received):
        check.navigate_to(url, "tls ready")
        if not received.wait(5):
            raise AssertionError("Replacement leaf did not reach HTTP after restart")
        check.seat.screenshot("replacement-accepted")
    expect_rejection(check, directory, "other-host", host="127.0.0.1")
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
    root = directory / "untrusted-root.pem"
    with (directory / "trust-first.pem").open("ab") as chain:
        chain.write(root.read_bytes())
    profile = directory / "profile"
    profile.mkdir()
    with start(binary, out / "01-review", profile) as check:
        approve(check, directory, certificate_fingerprint(root))
    store = profile / "data/browser/certificate-approvals.json"
    expected = [{"host": "localhost", "root_pem": root.read_text()}]
    assert json.loads(store.read_text()) == expected, "Unexpected stored trust scope"
    with start(binary, out / "02-restart", profile) as check:
        check_scope(check, directory)
        remove_root(check)
    with start(binary, out / "03-removed", profile) as check:
        expect_rejection(check, directory, "removed")
        confirm_root(
            check,
            directory,
            "trust-replacement",
            certificate_fingerprint(root),
            select_file=root,
        )
    assert json.loads(store.read_text()) == expected, (
        "The selected root was not saved for localhost"
    )
    print(
        "PASS host root review, cancel, confirmation, renewal, scope, removal and file selection"
    )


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
