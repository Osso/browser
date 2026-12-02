"""Real Enpass passkey round-trip in a private nested Wayland seat.

Run: python scripts/enpass_check.py /tmp/enpass-proof
The Enpass checkout is read-only; its build uses ../enpass/target.
"""

import argparse
from contextlib import contextmanager
import functools
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit
from urllib.request import urlopen

from layout import ROOT, tab_row
from links_check import navigate
from seat import FIXTURES, RangeHandler, Seat, serve_fixtures

ENPASS = ROOT.parent / 'enpass'
TARGET = ENPASS / 'target'
RP = ENPASS / 'browser/test-rp'


def prepare_vault(home):
    vault = home / 'Documents/Enpass/Vaults/test-rp'
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET))
    subprocess.run(
        ['cargo', 'run', '--example', 'test-rp-vault', '--', str(vault)],
        cwd=ENPASS,
        env=env,
        check=True,
        timeout=600,
    )
    metadata = vault / 'vault.json'
    metadata.write_text(json.dumps(json.loads(metadata.read_text()), indent=2))


@contextmanager
def relying_party(out):
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    log = out / 'rp.log'
    with log.open('w') as output:
        process = subprocess.Popen(
            ['node', str(RP / 'server.js')],
            env=dict(os.environ, PORT=str(port)),
            stdout=output,
            stderr=subprocess.STDOUT,
        )
        try:
            url = f'http://localhost:{port}/'
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f'RP exited: {log.read_text()}')
                if 'test RP on' in log.read_text():
                    with urlopen(url, timeout=2) as response:
                        assert response.status == 200
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError(f'RP not ready: {log.read_text()}')
            yield url, log
        finally:
            process.terminate()
            process.wait(timeout=5)


class SandboxHandler(RangeHandler):
    def end_headers(self):
        self.send_header('Content-Security-Policy', 'sandbox allow-scripts')
        super().end_headers()


def serve_sandbox():
    handler = functools.partial(SandboxHandler, directory=str(FIXTURES))
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def focus(seat, app_id):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        windows = json.loads(seat.run('niri', 'msg', '--json', 'windows'))
        matches = [window for window in windows if window['app_id'] == app_id]
        if len(matches) == 1:
            seat.run(
                'niri', 'msg', 'action', 'focus-window', '--id', str(matches[0]['id'])
            )
            time.sleep(0.4)
            return
        time.sleep(0.2)
    raise AssertionError(f'{app_id} window not found: {windows}')


def wait_text(seat, name, expected, timeout=10):
    deadline = time.monotonic() + timeout
    while True:
        image = seat.screenshot(name)
        text = seat.text(image)
        if expected.lower() in text.lower():
            print(f'PASS {name}: {image}', flush=True)
            return image
        if time.monotonic() >= deadline:
            raise AssertionError(f'{name}: expected {expected!r}; {image}\n{text}')
        time.sleep(0.2)


def click_word(seat, image, word):
    position = seat.find_text(image, word)
    if position is None:
        raise AssertionError(f'{word!r} not found in {image}: {seat.text(image)}')
    seat.click(*position)


def sign_in(seat, page):
    click_word(seat, page, 'Sign')


def click_prompt_button(seat, prompt, label, bounds, center):
    # Read the small button's label at the observed scale-1 geometry before
    # clicking; full-screen OCR misses these labels.
    with tempfile.TemporaryDirectory() as directory:
        crop = Path(directory) / 'button.png'
        subprocess.run(
            [
                'magick',
                str(prompt),
                '-crop',
                bounds,
                '+repage',
                '-resize',
                '400%',
                '-colorspace',
                'gray',
                '-threshold',
                '55%',
                '-negate',
                str(crop),
            ],
            check=True,
        )
        assert label in subprocess.check_output(
            ['tesseract', str(crop), 'stdout', '--psm', '7'], text=True
        ), prompt
    seat.click(*center)


def wait_chooser(seat, name, url):
    title = 'Choose a sign-in method'
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        windows = json.loads(seat.run('niri', 'msg', '--json', 'windows'))
        matches = [window for window in windows if window.get('title') == title]
        if matches:
            assert len(matches) == 1, windows
            image = seat.screenshot(name)
            text = seat.text(image)
            parsed = urlsplit(url)
            origin = f'{parsed.scheme}://{parsed.netloc}'
            for expected in (origin, 'Enpass', 'USB security key', 'Cancel'):
                if ''.join(expected.lower().split()) not in ''.join(text.lower().split()):
                    break
            else:
                print(f'PASS {name}: {image}', flush=True)
                return image
        time.sleep(0.2)
    raise AssertionError(f'chooser window {title!r} not found: {windows}')


def choose_enpass(seat, name, url):
    wait_chooser(seat, name, url)
    # Enpass can also appear in the underlying page title. Only activate the
    # default button on the focused native chooser.
    window = json.loads(seat.run('niri', 'msg', '--json', 'focused-window'))
    assert window['title'] == 'Choose a sign-in method', window['title']
    seat.key('Return')


def dismiss_chooser(seat, name, url):
    chooser = wait_chooser(seat, name, url)
    click_word(seat, chooser, 'Cancel')


def wait_prompt(seat, name, url):
    focus(seat, 'enpass-gui')
    image = wait_text(seat, name, 'PASSKEY SIGN-IN')
    parsed = urlsplit(url)
    origin = f'{parsed.scheme}://{parsed.netloc}'
    assert origin in seat.text(image), image
    return image


def verified_count(log):
    return sum(
        line.split()[:1] == ['VERIFIED'] for line in log.read_text().splitlines()
    )


def check_roundtrip(seat, url, log, binary):
    focus(seat, 'browser')
    navigate(seat, url)
    page = wait_text(seat, 'rp-ready', 'test relying party')
    sign_in(seat, page)
    dismiss_chooser(seat, 'dismiss-chooser', url)
    page = wait_text(seat, 'no-enpass', 'NotAllowedError', timeout=5)
    assert verified_count(log) == 0

    seat.run('niri', 'msg', 'action', 'spawn', '--', str(binary))
    focus(seat, 'enpass-gui')
    wait_text(seat, 'enpass-login', 'Enpass Vault')
    deadline = time.monotonic() + 10
    while not seat.enpass_socket.exists():
        if time.monotonic() >= deadline:
            raise AssertionError('Enpass socket not present in private seat')
        time.sleep(0.1)

    focus(seat, 'browser')
    sign_in(seat, page)
    choose_enpass(seat, 'select-enpass', url)
    focus(seat, 'enpass-gui')
    login = wait_text(seat, 'locked-request', 'Unlock to continue')
    click_word(seat, login, 'password')
    seat.type('audit-fixture')
    seat.key('Return')
    prompt = wait_prompt(seat, 'approve-prompt', url)
    click_prompt_button(seat, prompt, 'Approve', '62x22+768+368', (799, 378))
    focus(seat, 'browser')
    accepted = wait_text(seat, 'approve-verified', 'VERIFIED')
    assert verified_count(log) == 1, log.read_text()

    sign_in(seat, accepted)
    choose_enpass(seat, 'select-enpass-deny', url)
    prompt = wait_prompt(seat, 'deny-prompt', url)
    click_prompt_button(seat, prompt, 'Deny', '42x22+789+400', (810, 411))
    focus(seat, 'browser')
    wait_text(seat, 'denied', 'NotAllowedError')
    assert verified_count(log) == 1, log.read_text()


def check_abort(seat, fixture_url, popup_url):
    navigate(seat, fixture_url)
    page = wait_text(seat, 'abort-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')
    choose_enpass(seat, 'abort-chooser', fixture_url)
    wait_prompt(seat, 'abort-prompt', fixture_url)
    focus(seat, 'browser')
    click_word(seat, page, 'Abort')
    page = wait_text(seat, 'aborted', 'AbortError')
    focus(seat, 'enpass-gui')
    wait_text(seat, 'abort-prompt-closed', 'No item selected')
    focus(seat, 'browser')
    click_word(seat, page, 'Request')
    choose_enpass(seat, 'navigate-chooser', fixture_url)
    wait_prompt(seat, 'navigate-prompt', fixture_url)
    focus(seat, 'browser')
    navigate(seat, fixture_url + '&next=1')
    page = wait_text(seat, 'navigated', 'Ready')
    focus(seat, 'enpass-gui')
    wait_text(seat, 'navigate-prompt-closed', 'No item selected')
    focus(seat, 'browser')
    click_word(seat, page, 'Open')
    popup = wait_text(seat, 'popup-ready', 'Popup ready')
    click_word(seat, popup, 'Request')
    choose_enpass(seat, 'popup-chooser', popup_url)
    wait_prompt(seat, 'popup-prompt', popup_url)
    focus(seat, 'browser')
    click_word(seat, popup, 'Close')
    wait_text(seat, 'popup-closed', 'Enpass cancellation test')
    focus(seat, 'enpass-gui')
    wait_text(seat, 'close-prompt-closed', 'No item selected')


def check_opaque_origin(seat, url):
    with urlopen(url, timeout=2) as response:
        assert response.headers['Content-Security-Policy'] == 'sandbox allow-scripts'
    focus(seat, 'browser')
    navigate(seat, url)
    page = wait_text(seat, 'sandbox-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')
    wait_text(seat, 'sandbox-rejected', 'NotAllowedError', timeout=3)
    focus(seat, 'enpass-gui')
    # An unexpected socket request would wait for approval in the open vault.
    time.sleep(0.5)
    wait_text(seat, 'sandbox-no-prompt', 'No item selected', timeout=1)


def open_request_tab(seat, url, name):
    focus(seat, 'browser')
    seat.key('t', ('ctrl',))
    navigate(seat, url)
    page = wait_text(seat, name + '-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')


def abort_request_tab(seat, index, name):
    focus(seat, 'browser')
    seat.click(*tab_row(index))
    page = wait_text(seat, name + '-pending', 'Waiting for approval')
    click_word(seat, page, 'Abort')


def check_browser_cap(seat, fixture_url, second_url):
    open_request_tab(seat, fixture_url, 'cap-first')
    choose_enpass(seat, 'cap-first-chooser', fixture_url)
    wait_prompt(seat, 'cap-first-prompt', fixture_url)
    open_request_tab(seat, second_url, 'cap-second')
    choose_enpass(seat, 'cap-second-chooser', second_url)
    wait_text(seat, 'cap-second-waiting', 'Waiting for approval')
    open_request_tab(seat, fixture_url + '&third=1', 'cap-third')
    wait_text(seat, 'cap-third-rejected', 'NotAllowedError', timeout=3)

    # The vault answers one connection at a time. The second prompt must
    # appear after cancelling the first, proving that both slots were in use.
    abort_request_tab(seat, 1, 'cap-first')
    wait_prompt(seat, 'cap-second-prompt', second_url)
    # The second prompt takes focus immediately after the first aborts.
    focus(seat, 'browser')
    wait_text(seat, 'cap-first-aborted', 'AbortError')
    abort_request_tab(seat, 2, 'cap-second')
    focus(seat, 'enpass-gui')
    wait_text(seat, 'cap-no-third-prompt', 'No item selected')
    focus(seat, 'browser')
    wait_text(seat, 'cap-second-aborted', 'AbortError')

    # New tabs open at the end of the list, so the third tab is row 3.
    # Retrying the rejected third tab now succeeds in reaching the app.
    focus(seat, 'browser')
    seat.click(*tab_row(3))
    page = wait_text(seat, 'cap-retry-ready', 'NotAllowedError')
    click_word(seat, page, 'Request')
    choose_enpass(seat, 'cap-retry-chooser', fixture_url)
    wait_prompt(seat, 'cap-retry-prompt', fixture_url)
    abort_request_tab(seat, 3, 'cap-retry')
    focus(seat, 'enpass-gui')
    wait_text(seat, 'cap-retry-prompt-closed', 'No item selected')
    focus(seat, 'browser')
    wait_text(seat, 'cap-retry-aborted', 'AbortError')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/release/browser')
    parser.add_argument('--enpass', type=Path, default=TARGET / 'debug/enpass-gui')
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET))
    subprocess.run(
        ['cargo', 'build', '--bin', 'enpass-gui'],
        cwd=ENPASS,
        env=env,
        check=True,
        timeout=600,
    )
    server = serve_fixtures()
    popup_server = serve_fixtures()
    sandbox_server = serve_sandbox()
    credential = json.loads((RP / 'fixture.json').read_text())['credential_id']
    popup_port = popup_server.server_address[1]
    popup_url = f'http://localhost:{popup_port}'
    fixture_url = (
        f'http://localhost:{server.server_address[1]}/enpass-abort.html'
        f'?credential={credential}&popup_port={popup_port}'
    )
    try:
        with (
            tempfile.TemporaryDirectory(prefix='browser-enpass-home-') as home,
            relying_party(out) as (url, log),
        ):
            prepare_vault(Path(home))
            with Seat(
                [str(args.binary.resolve())],
                out,
                scale=1,
                env={'HOME': home, 'RUST_LOG': 'browser=debug,warn'},
            ) as seat:
                check_roundtrip(seat, url, log, args.enpass.resolve())
                check_abort(seat, fixture_url, popup_url)
                sandbox_url = fixture_url.replace(
                    f':{server.server_address[1]}/',
                    f':{sandbox_server.server_address[1]}/',
                )
                check_opaque_origin(seat, sandbox_url)
                second_url = fixture_url.replace(
                    f':{server.server_address[1]}/', f':{popup_port}/'
                )
                check_browser_cap(seat, fixture_url, second_url)
    finally:
        sandbox_server.shutdown()
        popup_server.shutdown()
        server.shutdown()


if __name__ == '__main__':
    main()
