"""Exercise the browser-only CA settings UI in a disposable private Seat.

Run: python scripts/ca_ui_check.py /tmp/NEW-OUTPUT
       --binary target/release/browser
Requires the existing release browser, bwrap, OpenSSL, Zenity, ImageMagick,
Tesseract and normal Seat tools. The CA and profile are synthetic and private
to this run.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from history_check import word_point
from layout import ROOT
from seat import Seat, is_unused_tmp_directory

WIDTH = 1280
HEIGHT = 720


def wait_for_text(seat: Seat, expected: str, timeout: float = 12) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        image = seat.screenshot("ui-checkpoint")
        last = " ".join(seat.text(image).lower().split())
        if " ".join(expected.lower().split()) in last:
            return last
        time.sleep(0.2)
    raise AssertionError(f"Expected {expected!r} on screen; saw {last!r}")


def wait_for_text_absent(
    seat: Seat, expected: str, absent: str, timeout: float = 12
) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        image = seat.screenshot("ui-checkpoint")
        last = " ".join(seat.text(image).lower().split())
        if (
            " ".join(expected.lower().split()) in last
            and " ".join(absent.lower().split()) not in last
        ):
            return last
        time.sleep(0.2)
    raise AssertionError(f"Expected {expected!r} without {absent!r}; saw {last!r}")


def create_ca(directory: Path) -> tuple[Path, str]:
    pem = directory / "synthetic-ca.pem"
    subprocess.run(
        [
            "openssl",
            "req",
            "-config",
            os.devnull,
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "2",
            "-subj",
            "/CN=Private Seat CA",
            "-keyout",
            os.devnull,
            "-out",
            str(pem),
        ],
        check=True,
        timeout=30,
        capture_output=True,
    )
    return pem, certificate_fingerprint(pem)


def certificate_fingerprint(pem: Path) -> str:
    der = subprocess.run(
        ["openssl", "x509", "-in", str(pem), "-outform", "DER"],
        check=True,
        timeout=15,
        capture_output=True,
    ).stdout
    return hashlib.sha256(der).hexdigest()


def preview_fingerprint(seat: Seat, image: Path) -> str:
    crop = seat.out / "fingerprint-line.png"
    _, y = word_point(image, (210, 140, WIDTH, HEIGHT), "256")
    subprocess.run(
        [
            "magick",
            str(image),
            "-crop",
            f"700x30+230+{y - 15}",
            "+repage",
            "-resize",
            "200%",
            str(crop),
        ],
        check=True,
        timeout=15,
        capture_output=True,
    )
    result = subprocess.run(
        [
            "tesseract",
            str(crop),
            "stdout",
            "--psm",
            "7",
            "-c",
            "tessedit_char_whitelist=0123456789abcdefABCDEF",
        ],
        check=True,
        timeout=15,
        capture_output=True,
        text=True,
    ).stdout.strip()
    recognized = "".join(char for char in result if char in "0123456789abcdefABCDEF")
    return recognized.removeprefix("A256").lower()


def click_label(seat: Seat, word: str):
    image = seat.screenshot("settings-control")
    point = seat.find_text(image, word)
    if point is None:
        raise AssertionError(f"Could not locate {word!r}; see {image}")
    seat.click(*point)


def choose_ca(seat: Seat, pem: Path) -> tuple[str, str]:
    click_label(seat, "Choose")
    wait_for_text(seat, "Choose a CA certificate")
    seat.key("l", ("ctrl",))
    seat.type(str(pem))
    seat.key("Return")
    preview = wait_for_text(seat, "Review certificate before import")
    image = seat.screenshot("certificate-preview")
    return preview, preview_fingerprint(seat, image)


def browser_command(binary: Path, workspace: Path) -> list[str]:
    return [
        "bwrap",
        "--ro-bind",
        "/",
        "/",
        "--bind",
        str(workspace),
        str(workspace),
        "--dev-bind",
        "/dev",
        "/dev",
        "--proc",
        "/proc",
        "--unshare-net",
        "--die-with-parent",
        "--",
        str(binary),
    ]


def run_check(binary: Path, out: Path) -> None:
    workspace = out / "workspace"
    workspace.mkdir()
    profile = workspace / "profile"
    profile.mkdir()
    pem, fingerprint = create_ca(profile)
    config = profile / "config"
    authority = config / "browser/authorities" / f"{fingerprint}.pem"
    seat_out = out / "seat"
    environment = {
        "TMPDIR": str(workspace),
        "HOME": str(profile),
        "XDG_CONFIG_HOME": str(config),
        "XDG_DATA_HOME": str(profile / "data"),
        "XDG_CACHE_HOME": str(profile / "cache"),
        "XDG_STATE_HOME": str(profile / "state"),
        "RUST_LOG": "browser=debug,warn",
    }

    with Seat(
        browser_command(binary, workspace),
        seat_out,
        width=WIDTH,
        height=HEIGHT,
        scale=1.0,
        env=environment,
    ) as seat:
        seat.wait_for_window("browser")
        seat.key("l", ("ctrl",))
        seat.type("about:config")
        seat.key("Return")
        wait_for_text(seat, "Certificates")
        seat.click(1075, 113)
        wait_for_text(seat, "Browser-only CA roots")
        wait_for_text(seat, "No browser-only CA roots are installed")
        if authority.exists():
            raise AssertionError(
                f"Profile CA already exists before import: {authority}"
            )
        seat.screenshot("empty-ca-list")

        preview, shown_fingerprint = choose_ca(seat, pem)
        if "cn=private seat ca" not in preview or shown_fingerprint != fingerprint:
            raise AssertionError(
                "Preview did not show the expected subject and fingerprint: "
                f"subject text={preview!r}; fingerprint OCR={shown_fingerprint!r}; "
                f"expected={fingerprint}"
            )
        click_label(seat, "Cancel")
        wait_for_text_absent(
            seat,
            "No browser-only CA roots are installed",
            "Review certificate before import",
        )
        if authority.exists():
            raise AssertionError("Cancel kept the preview or wrote a browser CA PEM")
        seat.screenshot("preview-cancelled")

        preview, shown_fingerprint = choose_ca(seat, pem)
        if "cn=private seat ca" not in preview or shown_fingerprint != fingerprint:
            raise AssertionError("Import preview did not match the synthetic CA")
        click_label(seat, "Trust")
        imported = wait_for_text(seat, "Imported CN=Private Seat CA")
        if not authority.is_file():
            raise AssertionError(f"Import did not create the profile PEM: {authority}")
        if "imported cn=private seat ca" not in imported:
            raise AssertionError(f"Import status omitted the CA subject: {imported!r}")
        imported_fingerprint = certificate_fingerprint(authority)
        if imported_fingerprint != fingerprint:
            raise AssertionError(
                f"Imported PEM fingerprint {imported_fingerprint} != {fingerprint}"
            )
        seat.screenshot("ca-imported")

        click_label(seat, "Remove")
        wait_for_text(seat, "Confirm remove")
        seat.screenshot("remove-confirmation")
        click_label(seat, "Confirm")
        wait_for_text_absent(
            seat,
            "No browser-only CA roots are installed",
            "CN=Private Seat CA",
        )
        if authority.exists():
            raise AssertionError(f"Removal left the browser CA PEM: {authority}")
        seat.screenshot("ca-removed")

    print(
        "PASS real file picker, exact subject/fingerprint preview, cancel without write, "
        "profile PEM import, settings removal, and PEM absence after removal"
    )
    print(f"evidence: {seat_out}")
    print(f"synthetic CA SHA-256: {fingerprint}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    binary = args.binary.resolve()
    if not is_unused_tmp_directory(out):
        parser.error("out must be a writable new or empty directory under /tmp")
    if not binary.is_file():
        parser.error(f"browser binary does not exist: {binary}")
    out.mkdir(parents=True, exist_ok=True)
    try:
        run_check(binary, out)
    finally:
        # Remove the private workspace key/profile only after Seat has stopped.
        workspace = out / "workspace"
        if workspace.exists():
            shutil.rmtree(workspace)
    return 0


if __name__ == "__main__":
    sys.exit(main())
