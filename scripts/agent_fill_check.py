"""Verify registered CLI → Browser → real Enpass in a private seat with a synthetic vault."""

import argparse
import json
import struct
from threading import Thread
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
from contextlib import contextmanager

from seat import ROOT, Seat, serve_fixtures
from logins_check import unlock_real_enpass
from enpass_check import ENPASS, focus, wait_text
from links_check import navigate


@contextmanager
def synthetic_enpass(path, origin, tab):
    """Answer one request with a test constant; never connect to a running vault."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with socket.socket(socket.AF_UNIX) as s:
        s.bind(str(path))
        s.listen(1)
        s.settimeout(12)
        seen = []

        def answer():
            conn, _ = s.accept()
            with conn, conn.makefile("rb") as f:
                size = struct.unpack("<I", f.read(4))[0]
                msg = json.loads(f.read(size))
                seen.append(msg)
                assert (
                    msg["type"] == "agent_fill"
                    and msg["origin"] == origin
                    and msg["username"] == "agent-test-user"
                    and msg["tab"] == int(tab)
                    and msg["document"]
                    and msg["request_id"]
                )
                data = json.dumps(
                    {
                        "type": "password",
                        "username": "agent-test-user",
                        "password": "fixture-agent-password",
                    }
                ).encode()
                conn.sendall(struct.pack("<I", len(data)) + data)

        thread = Thread(target=answer)
        thread.start()
        try:
            yield
        finally:
            thread.join(15)
            path.unlink()
        assert seen and not thread.is_alive()


def check(out):
    if out.exists():
        raise ValueError("use a fresh directory under the project target")
    out.mkdir(parents=True, mode=0o700)
    web = out / "web"
    web.mkdir()
    (web / "index.html").write_text("""<title>Agent test</title><h1>Agent test</h1>
    <form><input type=password autocomplete=current-password id=p></form><output>Waiting</output>
    <script>let p=document.querySelector('input'),s=document.querySelector('output');
    p.onchange=()=>s.textContent=p.value==='fixture-agent-password'?'Exact synthetic fill':'Unexpected input';
    document.forms[0].onsubmit=e=>{e.preventDefault();s.textContent='Unexpected submit'}</script>""")
    server = serve_fixtures(web)
    origin = f"http://localhost:{server.server_port}"
    cli = Path.home() / ".cargo/bin/browser-cli"
    desktop = out / "data/applications/browser.desktop"
    desktop.parent.mkdir(parents=True)
    shutil.copyfile(ROOT / "assets/browser.desktop", desktop)
    try:
        with tempfile.TemporaryDirectory(prefix="agent-fill-vault-") as folder:
            home = Path(folder)
            fixture = home / "Documents/Enpass/Vaults/test-rp"
            subprocess.run(
                [
                    str(ENPASS / "target/debug/examples/test-rp-vault"),
                    str(fixture),
                    origin,
                ],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            identity = home / ".cargo/bin/browser-cli"
            identity.parent.mkdir(parents=True)
            identity.symlink_to(cli)
            with Seat(
                [str(ROOT / "target/release/browser")],
                out,
                scale=1,
                env={"HOME": folder, "RUST_LOG": "browser=warn"},
            ) as seat:
                focus(seat, "browser")
                navigate(seat, origin + "/index.html")
                wait_text(seat, "ready", "Agent test")
                env = dict(seat.env)
                env.pop("BROWSER_CLI_SESSION", None)
                env.pop("BROWSER_CLI_TAB", None)

                def invoke(*args):
                    return subprocess.run(
                        [str(cli), "--browser", "shared", *args],
                        env=env,
                        capture_output=True,
                        text=True,
                        timeout=75,
                    )

                tabs = json.loads(invoke("--json", "tabs", "list").stdout)
                target = next(
                    row["id"] for row in tabs if row["url"] == origin + "/index.html"
                )

                def request(name="agent-test-user"):
                    return invoke(
                        "--tab",
                        target,
                        "enpass-fill",
                        "--origin",
                        origin,
                        "--username",
                        name,
                    )

                with socket.socket(socket.AF_UNIX) as sock:
                    sock.connect(str(seat.runtime / "browser/shared-tab.sock"))
                    arg = json.dumps({"origin": origin, "username": "agent-test-user"})
                    sock.sendall(
                        (
                            json.dumps(
                                {
                                    "tab": int(target),
                                    "command": "enpass_fill",
                                    "argument": arg,
                                }
                            )
                            + "\n"
                        ).encode()
                    )
                    assert json.loads(sock.makefile().readline()) == {
                        "ok": False,
                        "error": "denied",
                    }
                with synthetic_enpass(seat.enpass_socket, origin, target):
                    r = request()
                    assert r.returncode == 0, (r.stdout, r.stderr)
                    assert "fixture-agent-password" not in r.stdout + r.stderr
                    wait_text(seat, "synthetic-delivery", "Exact synthetic fill")
                navigate(seat, origin + "/index.html?real")
                wait_text(seat, "fresh-document", "Waiting")
                unlock_real_enpass(seat, ENPASS / "target/release/enpass-gui")
                command = [
                    str(cli),
                    "--browser",
                    "shared",
                    "--tab",
                    target,
                    "enpass-fill",
                    "--origin",
                    origin,
                    "--username",
                    "agent-test-user",
                ]
                with subprocess.Popen(
                    command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE
                ) as pending:
                    try:
                        focus(seat, "enpass-gui")
                        prompt = wait_text(seat, "native-consent", "agent-test-user")
                        text = seat.text(prompt).lower()
                        assert "allow" in text and origin in "".join(text.split()), text
                        assert pending.poll() is None
                    finally:
                        if pending.poll() is None:
                            pending.terminate()
                        pending.wait(5)
                wait_text(seat, "withdrawn", "Test RP Login")
                focus(seat, "browser")
                wait_text(seat, "no-fill-after-cancel", "Waiting")
                print(
                    "PASS: unregistered client denied; synthetic reply filled without submit or secret output; real temporary vault required native approval; client exit cancelled the request, leaving the field empty."
                )
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path)
    check(p.parse_args().out.resolve())
