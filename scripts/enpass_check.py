"""Real Enpass passkey round-trip in a private nested Wayland seat.

Run: python scripts/enpass_check.py target/enpass-proof
Use a fresh directory and prebuilt ../enpass/target/debug/{enpass-gui,examples/test-rp-vault}.
"""

import argparse
from collections import Counter
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from urllib.request import urlopen

from layout import (
    PAGE_MIDDLE,
    ROOT,
    TOOLBAR_HEIGHT,
    tab_row,
)
from links_check import navigate
from seat import FIXTURES, RangeHandler, Seat, read_image_text, serve_fixtures
from sidebar_check import words
from tab_menu_check import text_positions

ENPASS = ROOT.parent / 'enpass'
TARGET = ENPASS / 'target'
RP = ENPASS / 'browser/test-rp'
CHOOSER_HEADING = 'Choose a sign-in method'
CHOOSER_BUTTONS = ('Enpass', 'USB security key', 'Cancel')
REGISTRATION_ACCOUNT = 'new-user@localhost'
VAULT_APP = 'enpass-gui'
PASSKEY_APP = 'enpass-gui-passkey'


def prepare_browser_desktop(out, binary):
    # Seat sets XDG_DATA_HOME to out/data for both applications.
    desktop = out / 'data/applications/browser.desktop'
    desktop.parent.mkdir(parents=True)
    desktop.write_text(
        f'[Desktop Entry]\nType=Application\nName=Browser\nExec={binary} %u\n'
    )


def prepare_vault(home, *login_origin):
    vault = home / 'Documents/Enpass/Vaults/test-rp'
    generated = subprocess.run(
        [str(TARGET / 'debug/examples/test-rp-vault'), str(vault), *login_origin],
        stdout=subprocess.PIPE,
        text=True,
        env=dict(os.environ, HOME=str(home)),
        check=True,
        timeout=60,
    )
    metadata = vault / 'vault.json'
    metadata.write_text(json.dumps(json.loads(metadata.read_text()), indent=2))
    return [line.split()[1] for line in generated.stdout.splitlines() if line.startswith('item ')]


@contextmanager
def relying_party(log, *, platform=False):
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    server = [str(FIXTURES / 'enpass/server.js')] if platform else []
    with log.open('w') as output:
        process = subprocess.Popen(
            ['node', *server, str(RP / 'server.js')],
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


def wait_text(seat, name, expected, timeout=10, *, read=None):
    deadline = time.monotonic() + timeout
    while True:
        image = seat.screenshot(name)
        text = (read or seat.text)(image)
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
    crop = subprocess.run(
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
            'png:-',
        ],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    if label not in read_image_text(prompt, '--psm', '7', crop=crop):
        raise AssertionError(f'{label!r} not found on the button in {prompt}')
    seat.click(*center)


def url_origin(url):
    parsed = urlsplit(url)
    return f'{parsed.scheme}://{parsed.netloc}'


def normalized_chooser_lines(text):
    return [' '.join(line.split()) for line in text.splitlines() if line.strip()]


# The card is centered on the 1280x720 seat. Full-screen OCR misreads its small text.
CHOOSER_REGION = (420, 240, 440, 240)


def chooser_words(image, factor=3):
    return words(image, CHOOSER_REGION, factor=factor, psm=6)


def chooser_lines(image, factor):
    rows = {}
    for word, _, y in chooser_words(image, factor):
        row = next((top for top in rows if abs(top - y) <= 6), y)
        rows.setdefault(row, []).append(word)
    return [' '.join(row) for row in rows.values()]


def chooser_text(image):
    reads = [chooser_lines(image, factor) for factor in (3, 2, 4)]
    lines = reads[0]
    code = agreed_code('\n'.join(read) for read in reads)
    if code is not None:
        lines = [
            f'Browser code: {code}' if code_words(line) else line for line in lines
        ]
    return '\n'.join(lines)


def chooser_heading_visible(text):
    heading = ' '.join(CHOOSER_HEADING.casefold().split())
    return any(
        ' '.join(line.casefold().split()) == heading
        for line in normalized_chooser_lines(text)
    )


def chooser_problems(text, origin):
    lines = normalized_chooser_lines(text)
    problems = []
    if not chooser_heading_visible(text):
        problems.append(f'missing heading {CHOOSER_HEADING!r}')
    origin_key = ''.join(origin.casefold().split())
    if not any(''.join(line.casefold().split()) == origin_key for line in lines):
        problems.append(f'missing origin line {origin!r}')
    code_lines = [
        line for line in lines if re.search(r'Browser\s+code:', line, re.IGNORECASE)
    ]
    code = None
    if len(code_lines) != 1:
        problems.append(f'expected one Browser code line, got {code_lines!r}')
    else:
        match = re.fullmatch(
            r'Browser\s+code:\s*(\S+)', code_lines[0], re.IGNORECASE
        )
        if not match:
            problems.append(
                f'Browser code is not on its own line: {code_lines[0]!r}'
            )
        else:
            try:
                code = normalize_code(match.group(1))
            except AssertionError as error:
                problems.append(str(error))
    # OCR can drop the spaces inside a small button label.
    labels = {re.sub(r'\W+', '', label.casefold()): label for label in CHOOSER_BUTTONS}
    button_row = re.compile(f'(?:{"|".join(labels)})+')
    rows = [re.sub(r'\W+', '', line.casefold()) for line in lines]
    buttons = ' '.join(row for row in rows if button_row.fullmatch(row))
    for key, label in labels.items():
        if key not in buttons:
            problems.append(f'missing button {label!r}')
    return problems, code


def chooser_code_failed(problems):
    prefixes = (
        'Invalid Browser code',
        'Browser code is not on its own line',
        'expected one Browser code line',
    )
    return bool(problems) and all(problem.startswith(prefixes) for problem in problems)


def require_browser_chooser_window(seat):
    windows = json.loads(seat.run('niri', 'msg', '--json', 'windows'))
    separate = [
        window
        for window in windows
        if CHOOSER_HEADING.casefold()
        in (window.get('title') or '').casefold()
    ]
    if separate:
        raise AssertionError(
            'Unexpected separate provider chooser window '
            f'(found {len(separate)}): {separate}'
        )
    browsers = [window for window in windows if window.get('app_id') == 'browser']
    if len(browsers) != 1:
        raise AssertionError(
            'Expected one Browser window for provider chooser, '
            f'found {len(browsers)}: {windows}'
        )
    return browsers[0]


def capture_browser_window(seat, name, *, restore_focus=False):
    browser = require_browser_chooser_window(seat)
    previous = None
    if restore_focus:
        focused = json.loads(seat.run('niri', 'msg', '--json', 'focused-window'))
        if isinstance(focused, dict):
            previous = focused.get('id')
        if previous != browser['id']:
            seat.run(
                'niri',
                'msg',
                'action',
                'focus-window',
                '--id',
                str(browser['id']),
            )
            time.sleep(0.25)
    try:
        image = seat.screenshot(name)
        text = seat.text(image)
    finally:
        if restore_focus and previous is not None and previous != browser['id']:
            seat.run(
                'niri',
                'msg',
                'action',
                'focus-window',
                '--id',
                str(previous),
            )
            time.sleep(0.25)
    return image, text


def require_no_chooser(seat, stage):
    name = f'no-chooser-{stage.replace(" ", "-")}'
    image, text = capture_browser_window(seat, name, restore_focus=True)
    if chooser_heading_visible(text):
        raise AssertionError(
            f'Unexpected provider chooser during {stage}: {image}\n{text}'
        )


def wait_chooser(seat, name, url):
    focus(seat, 'browser')
    origin = url_origin(url)
    deadline = time.monotonic() + 10
    problems = ['provider chooser not found']
    image = None
    text = ''
    while time.monotonic() < deadline:
        require_browser_chooser_window(seat)
        image = seat.screenshot(name)
        text = chooser_text(image)
        problems, code = chooser_problems(text, origin)
        if not problems:
            print(f'PASS {name}: {image}', flush=True)
            return image, code
        if chooser_code_failed(problems):
            break
        time.sleep(0.2)
    raise AssertionError(
        f'{name}: in-window provider chooser not visible in Browser window: '
        f'{"; ".join(problems)}; {image}\n{text!r}'
    )


def click_chooser_label(seat, image, label):
    first = label.split()[0]
    targets = [(x, y) for word, x, y in chooser_words(image) if word == first]
    if not targets:
        raise AssertionError(f'Expected chooser button {label!r} in {image}')
    # The buttons are the last row of the card. Aim inside the label's first word.
    x, y = max(targets, key=lambda position: position[1])
    seat.click(x + 8, y + 6)


def choose_enpass(seat, name, url):
    image, code = wait_chooser(seat, name, url)
    click_chooser_label(seat, image, 'Enpass')
    return code


def dismiss_chooser(seat, name, url):
    chooser, _ = wait_chooser(seat, name, url)
    click_chooser_label(seat, chooser, 'Cancel')


# Enpass shifts the whole card while a status notification is present.
PROMPT_REGION = (412, 80, 460, 570)


def prompt_text(image, factor=4):
    return ' '.join(
        word for word, _, _ in words(image, PROMPT_REGION, factor=factor, psm=11)
    )


def normalize_code(value):
    code = value.lower().translate(str.maketrans('lio', '110'))
    if not re.fullmatch(r'[0-9a-f]{8}', code):
        raise AssertionError(f'Invalid Browser code: {value!r}')
    return code


def code_words(text):
    return re.findall(r'Browser code:\s*(\S+)', text, re.IGNORECASE)


def pairing_code(text):
    codes = code_words(text)
    if len(codes) != 1:
        raise AssertionError(f'Expected one Browser code: {text!r}')
    return normalize_code(codes[0])


def agreed_code(texts):
    """Return the one code that two reads share, without knowing the expected value."""
    counts = Counter()
    for text in texts:
        try:
            counts[pairing_code(text)] += 1
        except AssertionError:
            continue  # An invalid read cannot vote.
    agreed = [code for code, count in counts.items() if count >= 2]
    return agreed[0] if len(agreed) == 1 else None


def read_pairing_code(image, text):
    reads = [text, prompt_text(image, 2), prompt_text(image, 3)]
    code = agreed_code(reads)
    if code is None:
        values = [code_words(read) for read in reads]
        raise AssertionError(f'No Browser code consensus in {image}: {values}')
    return code


def wait_prompt(seat, name, url, heading, *, code=None, app_id=VAULT_APP):
    focus(seat, app_id)
    image = wait_text(seat, name, heading, read=prompt_text)
    origin = url_origin(url)
    # OCR can split the numeric port from the colon. Compare the whole origin.
    text = re.sub(r'(?<=localhost:) +(?=\d)', '', prompt_text(image))
    if heading not in text or origin not in text.split():
        raise AssertionError(
            f'Expected {heading} and origin {origin!r} in {image}: {text}'
        )
    if code is not None:
        prompt_code = read_pairing_code(image, text)
        if prompt_code != code:
            raise AssertionError(
                f'Browser code differs in {image}: Browser={code}, Enpass={prompt_code}'
            )
    return image


def request_pair(seat, name, url):
    code = choose_enpass(seat, f'{name}-chooser', url)
    return wait_pair_prompt(seat, f'{name}-prompt', url, code)


def wait_pair_prompt(seat, name, url, code):
    return wait_prompt(seat, name, url, 'PAIR BROWSER', code=code, app_id=PASSKEY_APP)


def windows_of(seat, app_id):
    windows = json.loads(seat.run('niri', 'msg', '--json', 'windows'))
    return [window for window in windows if window['app_id'] == app_id]


def window_center(window):
    position = window['layout']['tile_pos_in_workspace_view']
    size = window['layout']['window_size']
    return [start + length / 2 for start, length in zip(position, size)]


def require_dialog_over_browser(seat):
    deadline = time.monotonic() + 5
    while True:
        (dialog,) = windows_of(seat, PASSKEY_APP)
        (browser,) = windows_of(seat, 'browser')
        centers = window_center(dialog), window_center(browser)
        offset = max(abs(a - b) for a, b in zip(*centers))
        if dialog['is_floating'] and dialog['is_focused'] and offset <= 1:
            print('PASS passkey dialog is centered over Browser', flush=True)
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f'Dialog is not over Browser: {dialog}, {browser}')
        time.sleep(0.2)


def focus_page_beside_dialog(seat):
    # The dialog floats above the page: it can cover the buttons and spoil page OCR.
    (dialog,) = windows_of(seat, PASSKEY_APP)
    move = ('niri', 'msg', 'action', 'move-floating-window')
    seat.run(*move, '--id', str(dialog['id']), '-x', '+800')
    focus(seat, 'browser')


def wait_dialog_closed(seat, name, dialog_id=None):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        dialogs = windows_of(seat, PASSKEY_APP)
        if not any(dialog_id in (None, dialog['id']) for dialog in dialogs):
            print(f'PASS {name}', flush=True)
            return
        time.sleep(0.1)
    raise AssertionError(f'{name}: passkey dialog still open: {dialogs}')


def require_no_dialog(seat, name):
    # An unexpected request would open its dialog in the unlocked vault.
    time.sleep(1)
    dialogs = windows_of(seat, PASSKEY_APP)
    if dialogs:
        raise AssertionError(f'{name}: unexpected passkey dialog: {dialogs}')
    print(f'PASS {name}', flush=True)


def click_dialog_label(seat, prompt, label):
    # Ignore matching page text outside the centered dialog. Its buttons move
    # when the code is shown or a vault notification shifts the card.
    targets = text_positions(prompt, label, PROMPT_REGION)
    if len(targets) != 1:
        raise AssertionError(f'Expected one {label!r} in {prompt}: {targets}')
    seat.click(*targets[0])


def rp_ids(log, event):
    prefix = event + ' '
    return [
        line.removeprefix(prefix)
        for line in log.read_text().splitlines()
        if line.startswith(prefix)
    ]


def require_verified(log, expected):
    if rp_ids(log, 'VERIFIED') != expected:
        raise AssertionError(
            f'Expected verified credentials {expected}: {log.read_text()}'
        )


def start_vault(seat, binary):
    seat.run('niri', 'msg', 'action', 'spawn', '--', str(binary))
    focus(seat, VAULT_APP)
    login = wait_text(seat, 'enpass-login', 'Enpass Vault')
    deadline = time.monotonic() + 10
    while not seat.enpass_socket.exists():
        if time.monotonic() >= deadline:
            raise AssertionError('Enpass socket not present in private seat')
        time.sleep(0.1)
    return login


def unlock_fixture(seat, login):
    click_word(seat, login, 'password')
    seat.type('audit-fixture')
    seat.key('Return')


def check_denied_pair(seat, url, log, binary):
    focus(seat, 'browser')
    navigate(seat, url)
    page = wait_text(seat, 'rp-ready', 'test relying party')
    sign_in(seat, page)
    dismiss_chooser(seat, 'dismiss-chooser', url)
    page = wait_text(seat, 'no-enpass', 'NotAllowedError', timeout=5)
    require_verified(log, [])

    start_vault(seat, binary)
    focus(seat, 'browser')
    sign_in(seat, page)
    code = choose_enpass(seat, 'deny-chooser', url)
    wait_prompt(
        seat,
        'locked-request',
        url,
        'Enter your Enpass master password',
        app_id=PASSKEY_APP,
    )
    require_dialog_over_browser(seat)
    seat.type('audit-fixture')
    seat.key('Return')
    prompt = wait_pair_prompt(seat, 'deny-prompt', url, code)
    click_dialog_label(seat, prompt, 'Deny')
    wait_dialog_closed(seat, 'deny-prompt-closed')
    focus(seat, 'browser')
    wait_text(seat, 'denied', 'NotAllowedError')
    require_verified(log, [])


def check_roundtrip(seat, url, log, credential):
    navigate(seat, url)
    page = wait_text(seat, 'pair-ready', 'test relying party')
    sign_in(seat, page)
    prompt = request_pair(seat, 'approve', url)
    # Use the secondary button as a reference; the primary label is white on violet.
    (deny,) = text_positions(prompt, 'Deny', PROMPT_REGION)
    y = deny[1] - 51
    click_prompt_button(
        seat, prompt, 'Pair and sign in', f'137x24+700+{y - 12}', (766, y)
    )
    focus(seat, 'browser')
    accepted = wait_text(seat, 'approve-verified', 'VERIFIED')
    require_verified(log, [credential])

    sign_in(seat, accepted)
    choose_enpass(seat, 'repeat-chooser', url)
    wait_text(seat, 'repeat-verified', 'VERIFIED')
    require_verified(log, [credential, credential])


def check_platform_probe(seat, url, available):
    focus(seat, 'browser')
    navigate(seat, url)
    expected = str(available).lower()
    return wait_text(seat, f'platform-{expected}', f'Platform {expected}')


def register_platform_passkey(seat, url):
    page = check_platform_probe(seat, url, True)
    click_word(seat, page, 'Register')
    prompt = wait_prompt(seat, 'platform-save', url, 'SAVE PASSKEY')
    require_no_chooser(seat, 'platform registration')
    if f'Account: {REGISTRATION_ACCOUNT}' not in prompt_text(prompt):
        raise AssertionError(f'Wrong registration account in {prompt}')
    # The number of matching saved logins determines the last row's position.
    targets = text_positions(prompt, 'New item', (440, 280, 310, 240))
    if len(targets) != 1:
        raise AssertionError(f'Expected one New item target in {prompt}: {targets}')
    y = targets[0][1] - 15
    click_prompt_button(seat, prompt, 'Save', f'45x26+786+{y - 13}', (810, y))


def select_conditional_passkey(seat):
    # logins_check also imports the shared prompt helpers from this module.
    from logins_check import check_inline_key

    focus(seat, 'browser')
    key = check_inline_key(seat, 'Email', 'conditional', 'conditional pending')
    require_no_chooser(seat, 'pending conditional sign-in')
    # The key is at the right of the 300px Email field. Search only the
    # field's column, allowing the native list to open above or below it.
    x, y = key
    top = max(TOOLBAR_HEIGHT, y - 230)
    popup = (x - 308, top, 340, y + 230 - top)
    label = 'Use a passkey'
    page = seat.screenshot('conditional-pending')
    if text_positions(page, label, popup):
        raise AssertionError(f'{label} appeared before the inline icon click: {page}')
    seat.click(*key)
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        image = seat.screenshot('conditional-row')
        positions = text_positions(image, label, popup)
        if len(positions) == 1 and abs(positions[0][1] - y) > 20:
            require_no_chooser(seat, 'conditional row selection')
            print(f'PASS {label}: {image}', flush=True)
            seat.click(*positions[0])
            return
        time.sleep(0.2)
    raise AssertionError(f'Expected one native {label!r} row: {image}')


def check_platform_roundtrip(seat, url, log, seeded_id):
    register_platform_passkey(seat, url)
    select_conditional_passkey(seat)
    choose_enpass(seat, 'conditional-chooser', url)
    deadline = time.monotonic() + 10
    while not rp_ids(log, 'VERIFIED') and time.monotonic() < deadline:
        time.sleep(0.1)
    seat.screenshot('conditional-verified')
    registered = rp_ids(log, 'REGISTERED')
    if len(registered) != 1 or registered[0] in ('', seeded_id):
        raise AssertionError(f'Expected one new credential: {log.read_text()}')
    require_verified(log, registered)
    print('PASS conditional-verified: RP verified the new passkey', flush=True)


def check_abort(seat, fixture_url, popup_url):
    navigate(seat, fixture_url)
    page = wait_text(seat, 'abort-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')
    request_pair(seat, 'abort', fixture_url)
    focus_page_beside_dialog(seat)
    click_word(seat, page, 'Abort')
    page = wait_text(seat, 'aborted', 'AbortError')
    wait_dialog_closed(seat, 'abort-prompt-closed')
    focus(seat, 'browser')
    click_word(seat, page, 'Request')
    request_pair(seat, 'navigate', fixture_url)
    focus_page_beside_dialog(seat)
    navigate(seat, fixture_url + '&next=1')
    page = wait_text(seat, 'navigated', 'Ready')
    wait_dialog_closed(seat, 'navigate-prompt-closed')
    focus(seat, 'browser')
    click_word(seat, page, 'Open')
    popup = wait_text(seat, 'popup-ready', 'Popup ready')
    click_word(seat, popup, 'Request')
    request_pair(seat, 'popup', popup_url)
    focus_page_beside_dialog(seat)
    click_word(seat, popup, 'Close')
    wait_text(seat, 'popup-closed', 'Enpass cancellation test')
    wait_dialog_closed(seat, 'close-prompt-closed')


def check_opaque_origin(seat, url):
    with urlopen(url, timeout=2) as response:
        assert response.headers['Content-Security-Policy'] == 'sandbox allow-scripts'
    focus(seat, 'browser')
    navigate(seat, url)
    page = wait_text(seat, 'sandbox-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')
    wait_text(seat, 'sandbox-rejected', 'NotAllowedError', timeout=3)
    require_no_dialog(seat, 'sandbox-no-prompt')


def open_request_tab(seat, url, name):
    focus(seat, 'browser')
    seat.key('t', ('ctrl',))
    navigate(seat, url)
    page = wait_text(seat, name + '-ready', 'Enpass cancellation test')
    click_word(seat, page, 'Request')
    return page


def abort_request_tab(seat, index, name, page):
    """Find the button in `page`, a screenshot from before the dialog opened."""
    focus(seat, 'browser')
    seat.click(*tab_row(index))
    seat.move(*PAGE_MIDDLE)  # The tab preview covers the Abort button.
    wait_text(seat, name + '-pending', 'Waiting for approval')
    click_word(seat, page, 'Abort')


def check_browser_cap(seat, fixture_url, second_url):
    page = open_request_tab(seat, fixture_url, 'cap-first')
    request_pair(seat, 'cap-first', fixture_url)
    (first_dialog,) = windows_of(seat, PASSKEY_APP)
    focus_page_beside_dialog(seat)
    open_request_tab(seat, second_url, 'cap-second')
    code = choose_enpass(seat, 'cap-second-chooser', second_url)
    wait_text(seat, 'cap-second-waiting', 'Waiting for approval')
    open_request_tab(seat, fixture_url + '&third=1', 'cap-third')
    wait_text(seat, 'cap-third-rejected', 'NotAllowedError', timeout=3)

    # The vault answers one connection at a time. The second prompt must
    # appear after cancelling the first, proving that both slots were in use.
    abort_request_tab(seat, 1, 'cap-first', page)
    wait_dialog_closed(seat, 'cap-first-prompt-closed', first_dialog['id'])
    wait_pair_prompt(seat, 'cap-second-prompt', second_url, code)
    # The second prompt takes focus immediately after the first aborts.
    focus_page_beside_dialog(seat)
    wait_text(seat, 'cap-first-aborted', 'AbortError')
    abort_request_tab(seat, 2, 'cap-second', page)
    wait_dialog_closed(seat, 'cap-second-prompt-closed')
    require_no_dialog(seat, 'cap-no-third-prompt')
    focus(seat, 'browser')
    wait_text(seat, 'cap-second-aborted', 'AbortError')

    # New tabs open at the end of the list, so the third tab is row 3.
    # Retrying the rejected third tab now succeeds in reaching the app.
    focus(seat, 'browser')
    seat.click(*tab_row(3))
    seat.move(*PAGE_MIDDLE)
    page = wait_text(seat, 'cap-retry-ready', 'NotAllowedError')
    click_word(seat, page, 'Request')
    request_pair(seat, 'cap-retry', fixture_url)
    focus_page_beside_dialog(seat)
    abort_request_tab(seat, 3, 'cap-retry', page)
    wait_dialog_closed(seat, 'cap-retry-prompt-closed')
    focus(seat, 'browser')
    wait_text(seat, 'cap-retry-aborted', 'AbortError')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/release/browser')
    parser.add_argument('--enpass', type=Path, default=TARGET / 'debug/enpass-gui')
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error('use a fresh private seat output directory')
    out.mkdir(parents=True, exist_ok=True, mode=0o700)
    credential = json.loads((RP / 'fixture.json').read_text())['credential_id']
    with (
        serve_fixtures() as server,
        serve_fixtures() as popup_server,
        serve_fixtures(handler=SandboxHandler) as sandbox_server,
        tempfile.TemporaryDirectory(prefix='browser-enpass-home-') as home,
        # Denial starts a per-origin cooldown. Keep its RP on a separate port.
        relying_party(out / 'denied-rp.log') as (denied_url, denied_log),
        relying_party(out / 'rp.log') as (url, log),
        relying_party(out / 'platform-rp.log', platform=True) as (
            platform_url,
            platform_log,
        ),
    ):
        popup_port = popup_server.server_port
        popup_url = f'http://localhost:{popup_port}'
        fixture_path = (
            f'/enpass-abort.html?credential={credential}&popup_port={popup_port}'
        )
        fixture_url = f'http://localhost:{server.server_port}{fixture_path}'
        binary = args.binary.resolve()
        prepare_browser_desktop(out, binary)
        prepare_vault(Path(home))
        with Seat(
            [str(binary)],
            out,
            scale=1,
            env={'HOME': home, 'RUST_LOG': 'browser=debug,warn'},
        ) as seat:
            check_platform_probe(seat, platform_url, False)
            check_denied_pair(seat, denied_url, denied_log, args.enpass.resolve())
            check_abort(seat, fixture_url, popup_url)
            check_opaque_origin(
                seat, f'http://localhost:{sandbox_server.server_port}{fixture_path}'
            )
            check_browser_cap(seat, fixture_url, popup_url + fixture_path)
            check_roundtrip(seat, url, log, credential)
        # Restart both programs. Only the synthetic vault and private pairing persist.
        restarted = out / 'restarted'
        prepare_browser_desktop(restarted, binary)
        env = {'HOME': home, 'XDG_STATE_HOME': str(out / 'state')}
        with Seat([str(binary)], restarted, scale=1, env=env) as seat:
            focus(seat, 'browser')
            login = start_vault(seat, args.enpass.resolve())
            unlock_fixture(seat, login)
            wait_text(seat, 'restart-unlocked', 'No item selected')
            check_platform_roundtrip(seat, platform_url, platform_log, credential)


if __name__ == '__main__':
    main()
