"""Enpass password fill in the private Wayland seat, using a fake Enpass socket.

Build: cargo build --release --bins && cargo build --example vpointer
Run: python scripts/logins_check.py /tmp/logins-proof
"""

import argparse
import json
import socketserver
import struct
import threading
import time
from pathlib import Path
from queue import Queue

from enpass_check import focus, wait_text
from layout import ADDRESS_RIGHT, STYLE, TOOLBAR_CENTER_Y, TOOLBAR_HEIGHT, PAGE_MIDDLE, ROOT
from links_check import navigate
from seat import Seat, serve_fixtures
from toolbar_check import icon_brightness, ocr

KEY = (ADDRESS_RIGHT - STYLE['ADDRESS_PADDING'] - (STYLE['ADDRESS_HEIGHT'] - 2) // 2,
       TOOLBAR_CENTER_Y)
POPUP = (ADDRESS_RIGHT - 308, TOOLBAR_HEIGHT, ADDRESS_RIGHT, TOOLBAR_HEIGHT + 133)
POPUP_MESSAGE = (POPUP[0] + 9, POPUP[1] + 8, POPUP[2] - 9, POPUP[1] + 71)
SECOND_ACCOUNT = (POPUP[0] + 95, TOOLBAR_HEIGHT + 96)
ACCOUNTS = [
    {'id': 'other', 'title': 'Work account', 'username': 'work.user'},
    {'id': 'rp', 'title': 'Test RP Login', 'username': 'test-rp-user'},
]


class EnpassRequest(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(12)
        (size,) = struct.unpack('<I', self.rfile.read(4))
        request = json.loads(self.rfile.read(size))
        self.server.received.put(request)
        reply = self.reply(request)
        if reply is None:
            assert self.rfile.read(1) == b'', 'browser did not close the socket'
            self.server.cancelled.put(request)
            return
        data = json.dumps(reply).encode()
        self.wfile.write(struct.pack('<I', len(data)) + data)

    def reply(self, request):
        mode = self.server.mode
        if request['type'] == 'logins':
            if mode == 'locked':
                return {'type': 'locked'}
            return {'type': 'logins', 'accounts': ACCOUNTS}
        assert request['type'] == 'password' and request['id'] == 'rp', request
        if mode == 'hold':
            return None
        return {'type': 'password', 'username': 'test-rp-user', 'password': 'test-rp-password'}


class FakeEnpass(socketserver.ThreadingUnixStreamServer):
    def __init__(self, path):
        self.path = path
        self.mode = 'available'
        self.received = Queue()
        self.cancelled = Queue()
        super().__init__(str(path), EnpassRequest)

    def __enter__(self):
        self.thread = threading.Thread(target=self.serve_forever)
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.shutdown()
        self.thread.join()
        self.server_close()
        self.path.unlink()


def expect_request(fake, origin, kind, **fields):
    expected = {'type': kind, 'origin': origin, **fields}
    assert fake.received.get(timeout=10) == expected
    return expected


def popup_text(seat, name, *expected, absent=False, bounds=POPUP_MESSAGE):
    deadline = time.monotonic() + 10
    while True:
        image = seat.screenshot(name)
        seen = ocr(image, bounds)
        matches = [text.lower() in seen for text in expected]
        found = not any(matches) if absent else all(matches)
        if found:
            print(f'PASS {name}: {image}; {seen!r}', flush=True)
            return
        assert time.monotonic() < deadline, f'{image}: {expected!r} vs {seen!r}'
        time.sleep(.2)


def check_key(seat, origin):
    navigate(seat, origin.replace('localhost', '127.0.0.1') + '/logins-form.html')
    absent = wait_text(seat, 'key-hidden-on-insecure-origin', 'Waiting for credentials')
    navigate(seat, origin + '/logins-form.html')
    before = icon_brightness(absent, KEY)
    deadline = time.monotonic() + 10
    while True:
        present = seat.screenshot('key-visible-on-localhost')
        after = icon_brightness(present, KEY)
        if after > before + 40:
            print(f'PASS key icon brightness {before} -> {after}: {present}', flush=True)
            return
        assert time.monotonic() < deadline, f'expected a visible key at {KEY}; brightness {before} -> {after}'
        time.sleep(.2)


def check_fill(seat, origin, fake):
    seat.click(*KEY)
    expect_request(fake, origin, 'logins')
    popup_text(seat, 'accounts', 'Work account', 'work.user', 'Test RP Login', 'test-rp-user', bounds=POPUP)
    seat.click(*SECOND_ACCOUNT)
    expect_request(fake, origin, 'password', id='rp')
    wait_text(seat, 'filled', 'Verified credential fill and isolated delivery')
    assert 'test-rp-password' not in (seat.out / 'app.log').read_text(), 'password in log'


def check_cancellation(seat, origin, fake, name, dismiss):
    fake.mode = 'hold'
    seat.click(*KEY)
    expect_request(fake, origin, 'logins')
    popup_text(seat, f'{name}-accounts', 'Test RP Login', bounds=POPUP)
    seat.click(*SECOND_ACCOUNT)
    request = expect_request(fake, origin, 'password', id='rp')
    popup_text(seat, f'{name}-approval', 'Approve fill in Enpass')
    dismiss()
    assert fake.cancelled.get(timeout=10) == request
    popup_text(seat, f'{name}-closed', 'Enpass logins', absent=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/release/browser')
    args = parser.parse_args()
    server = serve_fixtures()
    origin = f'http://localhost:{server.server_address[1]}'
    try:
        with Seat([str(args.binary.resolve())], args.out.resolve(), scale=1,
                  env={'RUST_LOG': 'browser=debug,warn'}) as seat:
            focus(seat, 'browser')
            check_key(seat, origin)
            with FakeEnpass(seat.runtime / 'enpass-gui.sock') as fake:
                check_fill(seat, origin, fake)
                check_cancellation(seat, origin, fake, 'escape', lambda: seat.key('Escape'))
                check_cancellation(seat, origin, fake, 'outside', lambda: seat.click(*PAGE_MIDDLE))
                url = origin + '/logins-form.html?new-document'
                check_cancellation(seat, origin, fake, 'navigation', lambda: navigate(seat, url))
                wait_text(seat, 'new-document-unfilled', 'Waiting for credentials')
                fake.mode = 'locked'
                seat.click(*KEY)
                expect_request(fake, origin, 'logins')
                popup_text(seat, 'locked', 'Unlock Enpass to see logins')
                seat.key('Escape')
            seat.click(*KEY)
            popup_text(seat, 'not-running', 'Enpass not running')
    finally:
        server.shutdown()
        server.server_close()


if __name__ == '__main__':
    main()
