"""Check `browser-cli enpass-fill` with the real Enpass app on a private seat.

Uses a disposable vault, synthetic accounts, a stand-in Pi signer and the
installed browser-cli. Never uses the live vault, profile or signer.
"""

import argparse
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from enpass_check import (
    PASSKEY_APP,
    PROMPT_REGION,
    focus,
    prepare_vault,
    relying_party,
    require_verified,
    rp_ids,
    text_positions,
    wait_prompt,
    windows_of,
)
from links_check import navigate
from logins_check import (
    POPUP_WIDTH,
    focus_inline_field,
    inline_key_center,
    picker_command,
    popup_text,
    start_real_enpass,
    unlock_real_enpass,
    wait_text,
)
from seat import BROWSER_CLI, Seat, serve_fixtures
from shared_tab_check import CLI_TESTS

LIVE_ENPASS = Path("/srv/releases/enpass-gui/current/enpass-gui")
PAGE = """<!doctype html>
<title>Agent fill</title>
<form>
  <input id="user" autocomplete="username">
  <input id="secret" type="password">
</form>
<button id="clear">Clear</button>
<p id="status">Waiting</p>
<script>
  const [user, secret, status] = ['user', 'secret', 'status'].map(id => document.getElementById(id));
  const update = () => {
    const exact = user.value === 'agent-test-user' && secret.value === 'fixture-agent-password';
    if (user.value === 'agent-twin-user') {
      status.textContent = secret.value === 'fixture-twin-one' ? 'First twin' :
        secret.value === 'fixture-twin-two' ? 'Second twin' : 'Wrong twin';
    } else {
      status.textContent = exact ? 'Exact synthetic fill' : 'Waiting';
    }
  };
  document.addEventListener('input', update);
  document.getElementById('clear').onclick = () => { user.value = secret.value = ''; update(); };
  document.querySelector('form').onsubmit = event => {
    event.preventDefault();
    status.textContent = 'Unexpected submit';
  };
</script>
"""

TWO_STEPS = """<!doctype html>
<title>Agent fill in two steps</title>
<form>
  <input id="user" type="email">
  <div id="second" hidden><input id="shown" disabled><input id="secret" type="password"></div>
</form>
<button id="next">Next</button>
<p id="status">Waiting</p>
<script>
  const [user, second, shown, secret, status] =
    ['user', 'second', 'shown', 'secret', 'status'].map(id => document.getElementById(id));
  document.getElementById('next').onclick = () => {
    shown.value = user.value;
    user.hidden = true;
    second.hidden = false;
    status.textContent = `Step 2 of ${shown.value}`;
  };
  secret.oninput = () => {
    if (secret.value === 'fixture-agent-password') status.textContent = 'Exact synthetic fill';
  };
</script>
"""

# The fields of the XenForo form are behind the cookie notice or below the window.
BEHIND_NOTICE = """<!doctype html>
<title>Agent fill behind a notice</title>
<style>
  form { margin: 60vh 0 100vh }
  input { display: block; height: 40px; margin-bottom: 30px }
  #notice { position: fixed; inset: 55vh 0 0; background: silver }
</style>
<p id="status">Waiting</p>
<form action="/forum/login/login" method="post">
  <input id="_xfUid-1" type="text" name="login" autocomplete="username">
  <input id="_xfUid-2" type="password" name="password" autocomplete="current-password">
</form>
<div id="notice">Cookies</div>
<script>
  const { login, password } = document.forms[0].elements;
  document.addEventListener('input', () => {
    const exact = login.value === 'agent-test-user' && password.value === 'fixture-agent-password';
    document.getElementById('status').textContent = exact ? 'Exact synthetic fill' : 'Waiting';
  });
</script>
"""


class Cli:
    def __init__(self, env, origin):
        self.command = [BROWSER_CLI, "--browser", "browser", "--session", "agent-fill"]
        self.env = env
        self.origin = origin

    def run(self, *args):
        return subprocess.run(
            [*self.command, *args],
            env=self.env,
            check=False,
            capture_output=True,
            text=True,
            timeout=75,
        )

    def call(self, *args):
        result = self.run(*args)
        assert not result.returncode, f"{args[0]}: {result.stderr.strip()}"
        return result.stdout.strip()

    def check_status(self, expected):
        status = self.call("get", "text", "#status")
        assert status == expected, f"page status {status!r}, expected {expected!r}"

    def check_refused(self, name, message, *, origin=None, account="agent-test-user"):
        result = self.run(
            "enpass-fill", "--origin", origin or self.origin, "--username", account
        )
        assert result.returncode == 1, f"{name}: exit status {result.returncode}"
        error = result.stderr.strip()
        assert error.startswith(f"Error: Enpass fill {message}"), f"{name}: {error!r}"
        self.check_status("Waiting")
        print(f"PASS {name}: {message}")

    def check_filled(self):
        answer = self.call(
            "enpass-fill", "--origin", self.origin, "--username", "agent-test-user"
        )
        assert answer == "✓ Enpass fill completed", answer
        self.check_status("Exact synthetic fill")
        print("PASS unlocked vault: exact fill, no manual selection, no submission")


def check_two_steps(cli):
    cli.call("open", cli.origin + "/steps.html")
    cli.call("wait", "--ready", "#next")
    answer = cli.call(
        "enpass-fill", "--origin", cli.origin, "--username", "agent-test-user"
    )
    assert answer.startswith("✓ Username filled."), answer
    cli.call("click", "#next")
    cli.check_status("Step 2 of agent-test-user")
    cli.call("enpass-fill", "--origin", cli.origin, "--username", "agent-test-user")
    cli.check_status("Exact synthetic fill")
    print("PASS login in two steps: username, then password")


def check_behind_notice(cli):
    cli.call("open", cli.origin + "/notice.html")
    cli.call("wait", "--ready", "#notice")
    cli.call("enpass-fill", "--origin", cli.origin, "--username", "agent-test-user")
    cli.check_status("Exact synthetic fill")
    print("PASS fields behind a cookie notice and below the window")


def wait_verified(cli, log, count):
    deadline = time.monotonic() + 10
    while len(rp_ids(log, "VERIFIED")) < count:
        assert time.monotonic() < deadline, f"not verified: {log.read_text()}"
        time.sleep(0.1)
    assert "VERIFIED" in cli.call("get", "text", "body")


def check_code(cli):
    command = ["enpass-second-step", "--origin", cli.origin, "--username"]
    cli.call("open", cli.origin + "/several.html")
    cli.call("wait", "--ready", "#second")
    ambiguous = cli.run(*command, "agent-test-user")
    assert ambiguous.returncode == 1 and not ambiguous.stdout
    assert "more than one possible code field" in ambiguous.stderr
    cli.call("open", cli.origin + "/code.html")
    cli.call("wait", "--ready", "#code")
    cli.check_refused(
        "masked code is not a password",
        "unavailable: the page shows no username or password field",
    )
    denied = cli.run(*command, "nobody")
    assert denied.returncode == 1 and not denied.stdout
    assert denied.stderr.startswith("Error: Enpass second step denied:")
    cli.check_status("Waiting")
    filled = cli.run(*command, "agent-test-user")
    assert filled.returncode == 0 and not filled.stderr, "code fill failed"
    assert filled.stdout.strip() == "✓ One-time code filled. The form is not submitted"
    cli.call("wait", "#status[data-checked]")
    cli.check_status("Accepted")
    print("PASS one-time code: exact synthetic value, no password or submit")


def check_code_picker(seat, origin):
    focus(seat, "browser")
    navigate(seat, origin + "/code.html")
    field = focus_inline_field(seat, "Code", "picker-code", "Verification step")
    seat.click(*inline_key_center(field))
    _, _, right, bottom = field
    left = right - POPUP_WIDTH
    popup_text(
        seat,
        "picker-code-account",
        "Enpass one-time codes",
        "Agent fill fixture",
        bounds=(left, bottom, right, bottom + 85),
    )
    seat.click(left + 95, bottom + 50)
    wait_text(seat, "picker-code-result", "Accepted")


def check_two_step_passkey(cli, url, log):
    paired, repeated = rp_ids(log, "VERIFIED")
    cli.call("open", url + "agent-passkey.html")
    cli.call("wait", "--ready", "#use-passkey")
    cli.call("wait", "--ready", '#backup-code[autocomplete="one-time-code"]')
    cli.check_status("Step 2 of test-rp-user")
    refused = cli.run(
        "enpass-second-step", "--origin", url.rstrip("/"), "--username", "test-rp-user"
    )
    assert refused.returncode == 1 and not refused.stdout
    assert "Backup codes are not supported" in refused.stderr
    cli.check_status("Step 2 of test-rp-user")
    cli.call("click", "#use-passkey")
    cli.call("wait", "#accepted:not([hidden])")
    require_verified(log, [paired, repeated, paired])


def check_passkey(seat, cli, url, log):
    """The user works in another tab. Only the first request, which pairs, needs the user."""
    sign_in = url + "rp-sign-in.html"
    cli.call("open", sign_in)
    cli.call("wait", "--ready", "#sign-in")
    cli.call("click", "#sign-in")
    prompt = wait_prompt(seat, "agent-pair", url, "PAIR BROWSER", app_id=PASSKEY_APP)
    # OCR reads the black label of "Deny", not the white one of the button above it.
    ((x, y),) = text_positions(prompt, "Deny", PROMPT_REGION)
    seat.click(x, y - 51)
    wait_verified(cli, log, 1)

    cli.call("open", sign_in)
    cli.call("wait", "--ready", "#sign-in")
    cli.call("click", "#sign-in")
    wait_verified(cli, log, 2)
    assert not windows_of(seat, PASSKEY_APP), "Enpass asked again"
    print(
        "PASS passkey in a background tab: a paired Browser signs in without a dialog"
    )

    check_two_step_passkey(cli, url, log)
    assert not windows_of(seat, PASSKEY_APP), "Enpass asked again on the two-step page"
    print("PASS two-step verification: the site accepted the existing passkey")


def start_fills(seat, cli, enpass):
    cli.call("open", cli.origin + "/index.html")
    cli.call("wait", "--ready", "#clear")
    cli.check_refused("Enpass not running", "unavailable: Enpass does not run")
    start_real_enpass(seat, enpass)
    unlock_real_enpass(seat, "Agent Fill Fixture")


def check_fills(cli):
    no_match = "denied: Enpass did not find exactly one login"
    cli.check_refused(
        "other origin",
        "unavailable: the tab shows another origin",
        origin="http://localhost:1",
    )
    cli.check_refused("unknown account", no_match, account="nobody")
    cli.check_refused("account of another port", no_match, account="test-rp-user")
    cli.check_filled()
    check_two_steps(cli)
    check_behind_notice(cli)
    check_code(cli)
    cli.call("open", cli.origin + "/empty.html")
    cli.call("wait", "--ready", "#status")
    cli.check_refused(
        "no login field", "unavailable: the page shows no username or password field"
    )


def check_twins(cli, items):
    other, first, second = items
    account = ["--origin", cli.origin, "--username", "agent-twin-user"]
    for command in ["enpass-fill", "enpass-second-step"]:
        if command == "enpass-second-step":
            cli.call("open", cli.origin + "/code.html")
            cli.call("wait", "--ready", "#code")
        ambiguous = cli.run(command, *account)
        assert ambiguous.returncode == 1 and "2 items match" in ambiguous.stderr
        wrong = cli.run(command, *account, "--item", other)
        assert wrong.returncode == 1 and "denied" in wrong.stderr
        cli.check_status("Waiting")
        print(f"PASS {command}: count 2 and wrong username refused")
        if command == "enpass-fill":
            for item, status in [(first, "First twin"), (second, "Second twin")]:
                cli.call(command, *account, "--item", item)
                cli.check_status(status)
                cli.call("click", "#clear")
                cli.check_status("Waiting")
                print(f"PASS selected password: {status}")
        else:
            cli.call(command, *account, "--item", first)
            cli.call("wait", "#status[data-checked]")
            cli.check_status("Accepted")
            print("PASS selected code: First twin")


def check(out, binary, enpass, twins):
    sys.path.append(str(CLI_TESTS))
    from dummy_signer import Signer, cli_env

    assert not out.exists() or not any(out.iterdir()), "use a fresh output directory"
    app = picker_command(out, binary)
    web = out / "web"
    web.mkdir(parents=True)
    (web / "index.html").write_text(PAGE)
    fixture = Path(__file__).parent / "fixtures/agent-code.html"
    (web / "code.html").write_bytes(fixture.read_bytes())
    (web / "several.html").write_text(
        '<!doctype html><input autocomplete="one-time-code">'
        '<input id="second" autocomplete="one-time-code">'
    )
    (web / "steps.html").write_text(TWO_STEPS)
    (web / "notice.html").write_text(BEHIND_NOTICE)
    (web / "empty.html").write_text("<!doctype html><p id=status>Waiting</p>")
    with (
        serve_fixtures(web) as server,
        tempfile.TemporaryDirectory(prefix="browser-agent-fill-") as directory,
        relying_party(out / "passkey-rp.log", platform=True) as (
            passkey_url,
            passkey_log,
        ),
    ):
        origin = f"http://localhost:{server.server_port}"
        home = Path(directory) / "home"
        home.mkdir()
        items = prepare_vault(home, origin, *(["--twins"] if twins else []))
        signer_home = Path(directory) / "signer"
        signer_home.mkdir()
        signer = Signer(signer_home)
        signer.pin(out / "config", "browser")
        env = {"RUST_LOG": "browser=debug,warn", "HOME": str(home)}
        with Seat(app, out, scale=1, env=env) as seat:
            focus(seat, "browser")
            navigate(seat, origin + "/index.html")
            cli = Cli(cli_env(seat, signer), origin)
            start_fills(seat, cli, enpass)
            if twins:
                check_twins(cli, items)
                return
            check_fills(cli)
            check_passkey(seat, cli, passkey_url, passkey_log)
            check_code_picker(seat, origin)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="fresh output directory")
    parser.add_argument("--binary", type=Path, required=True, help="Browser to test")
    parser.add_argument("--enpass", type=Path, default=LIVE_ENPASS)
    parser.add_argument(
        "--twins", action="store_true", help="check duplicate login selection"
    )
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve(), args.enpass.resolve(), args.twins)
