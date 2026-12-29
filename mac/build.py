#!/usr/bin/env python3
"""Build and package Browser on macOS."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
from threading import Thread


MAC = Path(__file__).resolve().parent
ROOT = MAC.parent
OUTPUT = ROOT / "target" / "mac"


class FixtureHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        title = {"/first": "First", "/second": "Second"}.get(self.path)
        if title is None:
            self.send_error(404)
            return
        body = (
            f"<!doctype html><title>{title}</title>"
            f"<body style='background:#00ff00'><h1>{title}</h1>"
        ).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def run(*args, timeout=None):
    subprocess.run(args, cwd=ROOT, check=True, timeout=timeout)


def compile_swift(output, sources):
    run(
        "xcrun", "swiftc",
        "-swift-version", "5",
        "-j", "2",
        "-parse-as-library",
        "-target", f"{platform.machine()}-apple-macosx13.0",
        "-o", output,
        *sources,
    )


def run_smoke(executable, session_file):
    with ThreadingHTTPServer(("127.0.0.1", 0), FixtureHandler) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        url = f"http://127.0.0.1:{server.server_port}/first"
        try:
            for _ in range(2):
                run(executable, session_file, url, timeout=50)
        finally:
            server.shutdown()
            thread.join()


def run_tests(sources):
    tests = MAC / "Tests"
    with tempfile.TemporaryDirectory(prefix="tests-", dir=OUTPUT) as directory:
        temp = Path(directory)
        session_tests = temp / "SessionTests"
        compile_swift(
            session_tests, [MAC / "Sources" / "Session.swift", tests / "SessionTests.swift"]
        )
        run(session_tests)

        smoke = temp / "Smoke"
        smoke_sources = [source for source in sources if source.name != "App.swift"]
        compile_swift(smoke, [*smoke_sources, tests / "Smoke.swift"])
        run_smoke(smoke, temp / "session.json")


def package_app(sources):
    app = OUTPUT / "Browser.app"
    contents = app / "Contents"
    executable = contents / "MacOS" / "Browser"
    executable.parent.mkdir(parents=True, exist_ok=True)
    compile_swift(executable, sources)
    shutil.copyfile(MAC / "Info.plist", contents / "Info.plist")
    run("codesign", "--force", "--sign", "-", app)
    run("ditto", "-c", "-k", "--keepParent", app, OUTPUT / "Browser.zip")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--test", action="store_true", help="Run session and smoke tests before packaging."
    )
    options = parser.parse_args()

    try:
        OUTPUT.mkdir(parents=True, exist_ok=True)
        sources = sorted((MAC / "Sources").glob("*.swift"))
        if options.test:
            run_tests(sources)
        package_app(sources)
    except (OSError, subprocess.SubprocessError) as error:
        print(f"{parser.prog}: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
