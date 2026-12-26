"""Check per-browser CA imports with an isolated WPE process and Wayland seat.

Run: python scripts/ca_trust_check.py /tmp/NEW-OUTPUT --binary target/debug/browser
Requires an existing browser binary, bwrap, OpenSSL and the normal seat tools.
All fixture processes run without external network access. The imported anchor is
visible only through the browser process's private mount namespace.
"""

import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from ca_ui_check import certificate_fingerprint, wait_for_text
from layout import ROOT, page_crop
from seat import Seat, is_unused_tmp_directory
from site_connection_check import make_certificate, serve_page
from toolbar_check import ToolbarCheck, ocr

ERROR_PAGE = "this connection is not private"
READY_PAGE = "tls ready"


def imported_anchor(certificate: Path, directory: Path) -> Path:
    """Write one PEM trust anchor under its lowercase SHA-256 DER filename."""
    authority = directory / f"{certificate_fingerprint(certificate)}.pem"
    shutil.copyfile(certificate, authority)
    return authority


def browser_command(
    binary: Path, authorities: Path, mountpoint: Path, workspace: Path
) -> list[str]:
    """Launch the browser with only the fixture profile and anchor writable."""
    return [
        "bwrap",
        "--ro-bind",
        "/",
        "/",
        # The runtime directory of the Seat, where the browser puts its sockets.
        "--bind",
        "/tmp",
        "/tmp",
        "--bind",
        str(workspace),
        str(workspace),
        "--dev-bind",
        "/dev",
        "/dev",
        "--proc",
        "/proc",
        "--ro-bind",
        str(authorities),
        str(mountpoint),
        "--",
        str(binary),
    ]


def profile_environment(profile: Path) -> dict[str, str]:
    return {
        "HOME": str(profile),
        "XDG_CONFIG_HOME": str(profile / "config"),
        "XDG_DATA_HOME": str(profile / "data"),
        "XDG_CACHE_HOME": str(profile / "cache"),
        "XDG_STATE_HOME": str(profile / "state"),
        "RUST_LOG": "browser=debug,warn",
        "no_proxy": "localhost,127.0.0.1",
        "NO_PROXY": "localhost,127.0.0.1",
    }


def launch(
    binary: Path, out: Path, profile: Path, authorities: Path, workspace: Path
) -> Seat:
    mountpoint = profile / "config/browser/authorities"
    mountpoint.mkdir(parents=True, exist_ok=True)
    return Seat(
        browser_command(binary, authorities, mountpoint, workspace),
        out,
        env={**profile_environment(profile), "TMPDIR": str(workspace)},
        scale=1,
    )


def check_rejected(check: ToolbarCheck, url: str, received, name: str):
    received.clear()
    check.label = name
    check.location(url, lambda: check.navigate(url))
    required = (ERROR_PAGE, "site information", "address bar")

    def readable_page():
        text = ocr(check.snapshot(), page_crop(2, 5, 900, 400), psm=6)
        return all(phrase in text for phrase in required), text

    check.wait(readable_page)
    if received.is_set():
        raise AssertionError(
            f"{name}: server received a request with an untrusted certificate"
        )
    check.seat.screenshot(name)


def run_fixture(binary: Path, out: Path, workspace: Path):
    generated = workspace / "certificates"
    generated.mkdir()
    anchors = make_certificate(generated)
    authority_dir = workspace / "imported-authority"
    authority_dir.mkdir()
    anchor = imported_anchor(anchors / "root.pem", authority_dir)
    profile = workspace / "profile"
    profile.mkdir()
    empty_authority = workspace / "empty-authority"
    empty_authority.mkdir()

    with (
        serve_page(generated, cert="valid") as (valid_port, valid_request, _),
        serve_page(generated, cert="wrong-host") as (wrong_port, wrong_host_request, _),
    ):
        valid_url = f"https://localhost:{valid_port}/rejected"
        wrong_url = f"https://localhost:{wrong_port}/rejected"

        # A disposable, isolated profile must reject the synthetic CA by default.
        seat = launch(
            binary, out / "01-default-reject", profile, empty_authority, workspace
        )
        try:
            seat.wait_for_window("browser")
            check = ToolbarCheck(seat, "")
            check_rejected(check, valid_url, valid_request, "unknown-ca-rejected")
        finally:
            seat.close()

        # Importing the CA and restarting must allow the localhost certificate.
        seat = launch(
            binary, out / "02-imported-accept", profile, authority_dir, workspace
        )
        try:
            seat.wait_for_window("browser")
            check = ToolbarCheck(seat, "")
            valid_request.clear()
            check.label = "imported-ca-accepted"
            # Restoring this tab can precede focus; require a fresh request,
            # not a URI change when navigating to the same address.
            check.navigate(valid_url)
            check.page_heading(READY_PAGE)
            if not valid_request.wait(5):
                raise AssertionError(
                    "the trusted localhost request did not reach the fixture"
                )
            check.seat.screenshot("imported-ca-accepted")
            check.navigate("about:certs")
            wait_for_text(seat, "Browser-only CA roots")
            wait_for_text(seat, "Subject: CN=Private Seat CA")
            seat.screenshot("saved-root")

            check_rejected(check, wrong_url, wrong_host_request, "wrong-host-rejected")
        finally:
            seat.close()

        # Remove the anchor, restart again, and verify that trust is revoked.
        anchor.unlink()
        seat = launch(
            binary, out / "03-removed-reject", profile, authority_dir, workspace
        )
        try:
            seat.wait_for_window("browser")
            check = ToolbarCheck(seat, "")
            check_rejected(check, valid_url, valid_request, "removed-ca-rejected")
            check.navigate("about:certs")
            wait_for_text(seat, "No saved browser-only CA roots.")
        finally:
            seat.close()

    print(
        "PASS default rejection, imported-CA acceptance after restart, hostname rejection, and removal after restart"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    out = args.out.resolve()
    binary = args.binary.resolve()
    if not is_unused_tmp_directory(out):
        parser.error("out must be a writable new or empty directory under /tmp")
    if not binary.is_file():
        parser.error(f"browser binary does not exist: {binary}")
    out.mkdir(parents=True, exist_ok=True)

    if args.worker:
        with tempfile.TemporaryDirectory(
            prefix="browser-ca-workspace-", dir="/tmp"
        ) as tmp:
            # Seat creates XDG_RUNTIME_DIR in the worker. The inner mount
            # namespace permits browser socket writes only inside this workspace.
            tempfile.tempdir = tmp
            run_fixture(binary, out, Path(tmp))
        return 0

    command = [
        "bwrap",
        "--ro-bind",
        "/",
        "/",
        "--bind",
        "/tmp",
        "/tmp",
        "--dev-bind",
        "/dev",
        "/dev",
        "--proc",
        "/proc",
        "--unshare-net",
        "--die-with-parent",
        "--",
        sys.executable,
        str(Path(__file__).resolve()),
        str(out),
        "--binary",
        str(binary),
        "--worker",
    ]
    return subprocess.run(command, check=False, timeout=240).returncode


if __name__ == "__main__":
    sys.exit(main())
