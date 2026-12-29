"""Check JavaScript dialogs with the installed browser-cli on a local fixture.

Run with --browser browser or --browser agent on a host with that target running
and browser access enabled for the current Pi session.
"""

import argparse
import json
import os
import shutil
import subprocess
import time
import uuid
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread


PAGE = b"""<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Dialog smoke fixture</title>
<button id="start" type="button">Run dialog sequence</button>
<input id="terms" type="checkbox" onclick="this.dataset.answer = confirm('Smoke check')">
<script>
document.querySelector('#start').addEventListener('click', () => {
    const result = {
        alertReturned: alert('Smoke alert') === undefined,
        accepted: confirm('Smoke confirm'),
        answer: prompt('Smoke prompt', 'default answer'),
        dismissed: confirm('Smoke dismiss'),
    };
    const output = document.createElement('output');
    output.id = 'result';
    output.textContent = JSON.stringify(result);
    document.body.append(output);
}, {once: true});
</script>
"""
ANSWER = "synthetic prompt answer"
COMMAND_TIMEOUT = 15
DIALOG_TIMEOUT = 10


class FixtureHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/dialog.html":
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *_args):
        pass


@contextmanager
def serve_fixture():
    with ThreadingHTTPServer(("127.0.0.1", 0), FixtureHandler) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def show_dialog(call, timeout=COMMAND_TIMEOUT):
    output = call("--json", "dialog", "show", timeout=timeout)
    try:
        dialog = json.loads(output)
    except json.JSONDecodeError as error:
        raise AssertionError(
            f"Expected JSON from dialog show, got {output!r}"
        ) from error
    if dialog is None:
        return None
    if not isinstance(dialog, dict) or not isinstance(dialog.get("id"), str):
        raise AssertionError(f"Invalid dialog response: {dialog!r}")
    if not dialog["id"]:
        raise AssertionError(f"Empty dialog ID: {dialog!r}")
    return dialog


def wait_dialog(call, origin, kind, text, seen):
    deadline = time.monotonic() + DIALOG_TIMEOUT
    while (remaining := deadline - time.monotonic()) > 0:
        dialog = show_dialog(call, timeout=remaining)
        if dialog is not None:
            break
        time.sleep(min(0.1, max(0, deadline - time.monotonic())))
    else:
        raise AssertionError(f"Timed out waiting for {kind}: {text!r}")

    expected = (kind, text, origin)
    actual = (dialog.get("type"), dialog.get("text"), dialog.get("origin"))
    if actual != expected:
        raise AssertionError(f"Expected dialog {expected!r}, got {actual!r}")
    dialog_id = dialog["id"]
    if dialog_id in seen:
        raise AssertionError(f"Dialog ID was reused for {text!r}: {dialog_id!r}")
    seen.add(dialog_id)
    return dialog_id


def check_dialogs(call, origin):
    call("wait", "#start")
    call("click", "#start")
    seen = set()
    alert = wait_dialog(call, origin, "alert", "Smoke alert", seen)
    call("dialog", "accept", alert)
    confirm = wait_dialog(call, origin, "confirm", "Smoke confirm", seen)
    call("dialog", "accept", alert, refusal="stale dialog")
    call("dialog", "accept", confirm)
    prompt = wait_dialog(call, origin, "prompt", "Smoke prompt", seen)
    call("dialog", "answer", prompt, ANSWER)
    dismiss = wait_dialog(call, origin, "confirm", "Smoke dismiss", seen)
    call("dialog", "dismiss", dismiss)

    call("wait", "#result")
    expected = {
        "alertReturned": True,
        "accepted": True,
        "answer": ANSWER,
        "dismissed": False,
    }
    result = json.loads(call("get", "text", "#result"))
    if result != expected:
        raise AssertionError(f"Expected fixture result {expected!r}, got {result!r}")
    if (pending := show_dialog(call)) is not None:
        raise AssertionError(f"Dialog remained after the sequence: {pending!r}")


def check_dialog_of_an_edit(call, origin):
    call("check", "#terms", refusal="opened a javascript dialog")
    confirm = wait_dialog(call, origin, "confirm", "Smoke check", set())
    if json.loads(call("--json", "failed-requests")) is None:
        raise AssertionError("The failed requests were not readable behind a dialog")
    call("dialog", "accept", confirm)
    answer = call("get", "attr", "#terms", "data-answer")
    if answer != "true":
        raise AssertionError(f"Expected the answer to reach the page, got {answer!r}")


def check(cli, browser):
    session = f"dialog-smoke-{uuid.uuid4().hex}"
    env = dict(os.environ)
    env.pop("BROWSER_CLI_TAB", None)
    env.pop("BROWSER_CLI_SESSION", None)
    command = [cli, "--browser", browser, "--session", session]

    def call(*args, timeout=COMMAND_TIMEOUT, refusal=None):
        result = subprocess.run(
            [*command, *args],
            env=env,
            capture_output=True,
            check=False,
            text=True,
            timeout=timeout,
        )
        detail = f"exit {result.returncode}; stderr={result.stderr.strip()!r}"
        if refusal is not None:
            if result.returncode <= 0 or refusal not in result.stderr.lower():
                raise AssertionError(
                    f"Expected {args!r} to refuse with {refusal!r}: {detail}"
                )
        elif result.returncode != 0:
            raise RuntimeError(f"browser-cli {args!r} failed: {detail}")
        return result.stdout.strip()

    with serve_fixture() as origin:
        try:
            call("open", f"{origin}/dialog.html")
            check_dialogs(call, origin)
            check_dialog_of_an_edit(call, origin)
        finally:
            call("close")
    print(f"PASS {browser}: alert, confirm, prompt, dismiss, stale dialog ID, and the dialog of an edit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser", choices=("browser", "agent"), required=True)
    args = parser.parse_args()
    cli = shutil.which("browser-cli")
    if cli is None:
        parser.error("installed browser-cli was not found on PATH")
    check(cli, args.browser)


if __name__ == "__main__":
    main()
