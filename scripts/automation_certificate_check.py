"""Check that WPE WebDriver cannot inherit a normal profile's TLS approval.

Run: python scripts/automation_certificate_check.py /tmp/NEW-OUTPUT
     --binary target/release/browser
Requires a built browser, vpointer, WPEWebDriver, bwrap and the normal seat tools.
All processes use a disposable profile and a loopback-only network namespace.
"""

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import ProxyHandler, Request, build_opener

from layout import ROOT, page_crop
from seat import Seat
from site_connection_check import SiteCheck, make_certificate, serve_page
from toolbar_check import ocr

ADMIN_URL = "about:certificates"
ADMIN_DENIED = "open a normal browser window to manage site certificate approvals"
OPENER = build_opener(ProxyHandler({}))


def profile_environment(profile):
    env = {
        f"XDG_{name}_HOME": str(profile / name.lower())
        for name in ("DATA", "CONFIG", "CACHE", "STATE")
    }
    return dict(env, HOME=str(profile), RUST_LOG="browser=debug,warn")


def webdriver_request(base, path, method="GET", body=None, timeout=30):
    request = Request(
        base + path,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json"},
        method=method,
    )
    try:
        response = OPENER.open(request, timeout=timeout)
    except HTTPError as error:
        response = error
    with response:
        return response.status, json.load(response)["value"]


def webdriver_ok(base, path, method="GET", body=None, timeout=30):
    status, value = webdriver_request(base, path, method, body, timeout)
    assert status == 200, (path, status, value)
    return value


def wait_for_driver(base):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        try:
            if webdriver_ok(base, "/status", timeout=1)["ready"]:
                return
        except URLError:
            time.sleep(0.1)
    raise AssertionError("private WPEWebDriver did not become ready")


def check_automation(binary, out, env, http_url, tls_url, received):
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        port = reserve.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    with Seat(
        ["/usr/bin/WPEWebDriver", "--host=127.0.0.1", f"--port={port}"],
        out,
        env=env,
        scale=1,
    ) as seat:
        wait_for_driver(base)
        session = webdriver_ok(
            base,
            "/session",
            "POST",
            {
                "capabilities": {
                    "alwaysMatch": {
                        "browserName": "Browser",
                        "acceptInsecureCerts": False,
                        "wpe:browserOptions": {
                            "binary": str(binary),
                            "args": ["--automation"],
                        },
                    }
                }
            },
            timeout=40,
        )
        path = f"/session/{session['sessionId']}"
        try:
            assert session["capabilities"]["acceptInsecureCerts"] is False, session
            handles = webdriver_ok(base, path + "/window/handles")
            assert len(handles) == 1, handles
            webdriver_ok(base, path + "/window", "POST", {"handle": handles[0]})

            webdriver_ok(base, path + "/url", "POST", {"url": http_url})
            assert webdriver_ok(base, path + "/title") == "HTTP READY"
            seat.wait_for_window("browser")
            windows = json.loads(seat.run("niri", "msg", "--json", "windows"))
            assert any(
                window["app_id"] == "browser"
                and os.path.samefile(f"/proc/{window['pid']}/exe", binary)
                for window in windows
            ), windows

            # WebKit handles the TLS failure by loading our local error document,
            # so WebDriver reports successful navigation to that document (not
            # successful TLS). Require the rendered error and no server request.
            webdriver_ok(base, path + "/url", "POST", {"url": tls_url})
            check = SiteCheck(seat, "")
            check.label = "tls-rejection"
            check.tls_error_page()
            assert not received.is_set(), "automation inherited the normal TLS approval"
            print(
                "PASS WebDriver navigation displayed the TLS error page; no HTTPS request reached the fixture",
                flush=True,
            )

            webdriver_ok(base, path + "/url", "POST", {"url": http_url})
            assert webdriver_ok(base, path + "/title") == "HTTP READY"

            # Native internal pages are not WebKit DOM documents. Exercise the
            # browser's address bar in the same automation process instead.
            check.label = "native-admin-denied"
            check.navigate(ADMIN_URL)

            def denied():
                text = " ".join(
                    ocr(check.snapshot(), page_crop(2, 5, 900, 300)).split()
                )
                return ADMIN_DENIED in text, text

            check.wait(denied)
            assert not received.is_set(), (
                "automation sent a request after TLS rejection"
            )
            print(
                "PASS native certificate admin denied in the automation window (not a WebDriver DOM check)",
                flush=True,
            )
        finally:
            webdriver_ok(base, path, "DELETE")


def run_fixture(binary, out, workspace):
    directory = workspace / "certificates"
    directory.mkdir()
    make_certificate(directory)
    profile = workspace / "profile"
    profile.mkdir()
    env = profile_environment(profile)

    # Use new TLS server contexts for each launch, so a resumed TLS session
    # cannot account for either the normal acceptance or automation rejection.
    with serve_page(directory, cert="trust-first") as (port, received, _):
        url = f"https://localhost:{port}/rejected"
        with Seat([str(binary)], out / "01-approve", env=env, scale=1) as seat:
            seat.wait_for_window("browser")
            check = SiteCheck(seat, "")
            check.label = "normal-approval"
            check.approve_certificate(url, received)

    with serve_page(directory, cert="trust-first") as (port, received, _):
        url = f"https://localhost:{port}/rejected"
        with Seat([str(binary)], out / "02-normal-restart", env=env, scale=1) as seat:
            seat.wait_for_window("browser")
            check = SiteCheck(seat, "")
            check.label = "normal-restart"
            check.navigate_to(url, "tls ready")
            assert received.wait(5), "normal profile lost its TLS approval on restart"
    print("PASS normal profile accepted the same certificate after restart", flush=True)

    store = profile / "data/browser/certificate-approvals.json"
    approvals = store.read_bytes()
    with (
        serve_page(directory, cert="trust-first") as (tls_port, received, _),
        serve_page(directory) as (http_port, _, _),
    ):
        check_automation(
            binary,
            out / "03-automation",
            env,
            f"http://localhost:{http_port}/",
            f"https://localhost:{tls_port}/rejected",
            received,
        )
    assert store.read_bytes() == approvals, (
        "automation changed normal profile approvals"
    )
    print("PASS normal approval store unchanged", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    out, binary = args.out.resolve(), args.binary.resolve()
    if not out.is_relative_to("/tmp") or (out.exists() and any(out.iterdir())):
        parser.error("out must be a new or empty directory under /tmp")
    if not binary.is_file():
        parser.error(f"browser binary does not exist: {binary}")
    if args.worker:
        with tempfile.TemporaryDirectory(
            prefix="browser-automation-tls-", dir="/tmp"
        ) as tmp:
            run_fixture(binary, out, Path(tmp))
        return 0
    out.mkdir(parents=True, exist_ok=True)
    return subprocess.run(
        [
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
            "--setenv",
            "NO_PROXY",
            "localhost,127.0.0.1",
            "--setenv",
            "no_proxy",
            "localhost,127.0.0.1",
            "--",
            sys.executable,
            str(Path(__file__).resolve()),
            str(out),
            "--binary",
            str(binary),
            "--worker",
        ],
        timeout=240,
        check=False,
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
