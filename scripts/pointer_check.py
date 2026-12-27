"""Check the pointer of `click` and `hover`: it moves like a hand and keeps its place in the
tab, does not hold other tabs, and never presses after a dialog, a navigation or a closed tab.

Build the browser, then run:
    python scripts/pointer_check.py OUT --browser browser|agent --binary PATH
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import json
import shutil
import socket
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock

from background_tab_check import Signer, wait_for
from seat import Seat, serve_fixtures

# Both documents have #go at the same place, so a press after a navigation would hit it.
# It is small and far from the corner, so the movement to it takes hundreds of milliseconds.
PAGE = """<!doctype html><title>NAME</title>
<style>button { position: fixed; width: 60px; height: 30px }</style>
<button id=corner style="left: 5px; top: 5px">Corner</button>
<button id=go style="right: 40px; bottom: 40px">Go</button>
<script>
// browser-cli runs its scripts in another world, which shares only the DOM and the storage.
const shared = document.body.dataset;
shared.log = "[]";
const actions = {
  navigate: () => (location.href = "Next.html"),
  alert: () => setTimeout(() => alert("stop")),
};
for (const type of ["mousemove", "mousedown", "mouseup", "click"])
  addEventListener(type, (event) => {
    const log = JSON.parse(shared.log);
    log.push([type, event.clientX, event.clientY, performance.now(), event.isTrusted]);
    shared.log = JSON.stringify(log);
    if (type !== "mousemove") localStorage.presses = Number(localStorage.presses ?? 0) + 1;
    else if (log.length === 5) actions[shared.action]?.();
  });
</script>"""
APP_IDS = {"browser": "browser", "agent": "browser-agent"}
DISTANCE = 300


class Cli:
    def __init__(self, path: Path, signer: Signer):
        self.path = path
        self.signer = signer
        # The signer uses one file for each message.
        self.signing = Lock()

    def reply(self, command, tab, argument="", **extra):
        request = {"tab": tab, "command": command, "argument": argument, **extra}
        with self.signing:
            request["capability"] = self.signer.token(request)
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(12)
            client.connect(str(self.path))
            client.sendall(json.dumps(request).encode() + b"\n")
            return json.loads(client.makefile().readline())

    def call(self, command, tab, argument="", **extra):
        reply = self.reply(command, tab, argument, **extra)
        assert reply["ok"], (command, reply)
        return reply["result"]

    def eval(self, tab, script):
        return json.loads(self.call("eval", tab, script))

    def take_log(self, tab):
        script = "const {log} = document.body.dataset; document.body.dataset.log = '[]'; log"
        return json.loads(self.eval(tab, script))

    def open(self, address):
        row = json.loads(self.call("new", 0, address))
        name = address.rsplit("/", 1)[1].removesuffix(".html")
        wait_for(
            lambda: self.call("title", row["id"]), lambda t: t == name, "no page"
        )
        return row


def check_path(cli: Cli, tab: int):
    cli.call("hover", tab, "#corner")
    first = cli.take_log(tab)
    assert first and all(kind == "mousemove" for kind, *_ in first), first
    assert cli.call("click", tab, "#go")
    log = cli.take_log(tab)
    moves = [row for row in log if row[0] == "mousemove"]
    assert [row[0] for row in log if row[0] != "mousemove"] == ["mousedown", "mouseup", "click"]
    assert all(row[4] for row in log), log
    assert len(moves) > 10, moves
    start, end = first[-1], moves[-1]
    gap = max(abs(moves[0][1] - start[1]), abs(moves[0][2] - start[2]))
    assert gap < 30, (start, moves[0])
    assert abs(end[1] - start[1]) > DISTANCE and abs(end[2] - start[2]) > DISTANCE
    down, up = log[len(moves)], log[len(moves) + 1]
    assert down[1:3] == end[1:3] == up[1:3], (end, down, up)
    assert up[3] - down[3] > 40, (down, up)
    assert 800 < end[3] - moves[0][3] < 2000, moves
    print(f"PASS a hand of {len(moves)} moves in {end[3] - moves[0][3]:.0f} ms")


def check_direct(cli: Cli, tab: int):
    cli.call("click", tab, "#corner")
    cli.take_log(tab)
    cli.call("click_direct", tab, "#go")
    kinds = [row[0] for row in cli.take_log(tab)]
    assert kinds == ["mousemove", "mousedown", "mouseup", "click"], kinds
    cli.call("hover_direct", tab, "#corner")
    kinds = [row[0] for row in cli.take_log(tab)]
    assert kinds == ["mousemove"], kinds
    print("PASS the direct commands send one move")


def check_other_tab(cli: Cli, tab: int, other: int):
    with ThreadPoolExecutor() as pool:
        started = time.monotonic()
        click = pool.submit(cli.call, "click", tab, "#go")
        waits = []
        while not click.done():
            asked = time.monotonic()
            cli.call("title", other)
            waits.append(time.monotonic() - asked)
        elapsed = time.monotonic() - started
    assert len(waits) > 3 and max(waits) < 0.25, waits
    print(f"PASS another tab answers {len(waits)} times in a click of {elapsed:.2f} s")


def check_interruptions(cli: Cli, origin: str):
    def interrupted(action):
        row = cli.open(f"{origin}/Page.html")
        tab = row["id"]
        cli.call("hover", tab, "#corner")
        cli.take_log(tab)
        cli.eval(tab, f"localStorage.presses = 0; document.body.dataset.action = '{action}'")
        reply = cli.reply("click", tab, "#go")
        assert not reply["ok"], reply
        return row, reply["error"]

    row, error = interrupted("navigate")
    assert "document changed" in error, error
    wait_for(lambda: cli.call("title", row["id"]), lambda t: t == "Next", "no page")
    assert cli.eval(row["id"], "Number(localStorage.presses)") == 0
    print("PASS a navigation stops the click")

    row, error = interrupted("alert")
    assert "dialog" in error.lower(), error
    target = {"instance": row["instance"]}
    dialog = json.loads(cli.call("dialog", row["id"], **target))
    answer = json.dumps({"action": "dismiss", "id": dialog["id"]})
    cli.call("dialog_reply", row["id"], answer, **target)
    assert cli.eval(row["id"], "Number(localStorage.presses)") == 0
    print("PASS a dialog stops the click")

    row = cli.open(f"{origin}/Page.html")
    cli.call("hover", row["id"], "#corner")
    with ThreadPoolExecutor() as pool:
        click = pool.submit(cli.reply, "click", row["id"], "#go")
        time.sleep(0.25)
        cli.call("close", row["id"])
        reply = click.result()
    assert not reply["ok"], reply
    print(f"PASS a closed tab stops the click: {reply['error']}")


def check(out: Path, app: str, binary: Path):
    web = out / "web"
    web.mkdir(parents=True)
    for name in ("Page", "Next"):
        (web / f"{name}.html").write_text(PAGE.replace("NAME", name))
    signer = Signer(out, out / "config")
    config = out / "config" / app
    if app != "browser":
        config.mkdir(parents=True)
        shutil.copy2(out / "config/browser/signed-picker-pin.txt", config)
    with (
        serve_fixtures(web) as server,
        Seat([str(binary)], out, renderer="pixman", scale=1) as seat,
    ):
        path = seat.runtime / app / "shared-tab.sock"
        wait_for(path.exists, bool, "shared-tab socket", timeout=20)
        cli = Cli(path, signer)
        origin = f"http://localhost:{server.server_port}"
        tab, other = (cli.open(f"{origin}/Page.html")["id"] for _ in range(2))
        check_path(cli, tab)
        check_direct(cli, tab)
        check_other_tab(cli, tab, other)
        check_interruptions(cli, origin)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--browser", choices=tuple(APP_IDS), required=True)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    check(args.out.resolve(), APP_IDS[args.browser], args.binary.resolve())
