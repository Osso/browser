"""Check microphone and camera requests on a private Wayland seat with WebKit's mock devices.

Run: python3 -B scripts/media_permission_check.py OUT [--binary PATH] [--engine HALCYON] [--case NAME]
The binary must be a debug build: only that one has the mock devices (`BROWSER_MOCK_CAPTURE`).
HALCYON is mounted over the installed engine for the browser under test only.
"""

import argparse
import http.server
import json
import sys
import threading
import time
from pathlib import Path

from desktop_downloads_check import TOP, wait_for
from layout import PAGE_X, ROOT, SCREEN_WIDTH, page_point
from links_check import navigate
from print_check import INSTALLED_ENGINE
from seat import FixtureServer, Seat
from sidebar_check import words

PAGE = """<!doctype html><title>Media fixture</title><style>body{margin:0}
video{display:block;width:320px;height:240px}</style><video autoplay muted playsinline></video><script>
const report = result => fetch('/report', {method: 'POST', body: JSON.stringify(result)});
const video = document.querySelector('video');
const kinds = stream => stream.getTracks().map(t => t.kind + ':' + t.readyState).sort();
async function playing() {
  while (!video.videoWidth || video.currentTime < 1) await new Promise(r => setTimeout(r, 100));
}
async function ask(wanted) {
  try {
    const stream = await navigator.mediaDevices.getUserMedia(wanted);
    if (wanted.video) { video.srcObject = stream; await playing(); }
    report({tracks: kinds(stream), width: video.videoWidth});
    return stream;
  } catch (error) { report({error: error.name}); }
}
async function call() {
  const stream = await ask({audio: true, video: true});
  const [near, far] = [new RTCPeerConnection(), new RTCPeerConnection()];
  near.onicecandidate = e => far.addIceCandidate(e.candidate);
  far.onicecandidate = e => near.addIceCandidate(e.candidate);
  const received = new MediaStream();
  far.ontrack = e => { received.addTrack(e.track); video.srcObject = received; };
  stream.getTracks().forEach(track => near.addTrack(track, stream));
  await near.setLocalDescription();
  await far.setRemoteDescription(near.localDescription);
  await far.setLocalDescription();
  await near.setRemoteDescription(far.localDescription);
  const bytes = {};
  while (!(bytes.audio > 1000 && bytes.video > 10000)) {
    await new Promise(r => setTimeout(r, 200));
    for (const s of (await far.getStats()).values())
      if (s.type === 'inbound-rtp') bytes[s.kind] = s.bytesReceived;
  }
  await playing();
  report({state: far.connectionState, received: kinds(received), bytes, width: video.videoWidth});
}
report({loaded: location.pathname});
%s</script>"""
PAGES = {
    "/microphone": "ask({audio: true})",
    "/camera": "ask({video: true})",
    "/both": "ask({audio: true, video: true})",
    "/twice": "ask({audio: true}).then(() => ask({audio: true}))",
    "/later": "setTimeout(() => ask({audio: true}), 4000)",
    "/screen": "onclick = () => navigator.mediaDevices.getDisplayMedia({video: true})"
    ".then(() => report({shared: true}), e => report({error: e.name}))",
    "/call": "call().catch(e => report({failed: String(e)}))",
    "/plain": "",
}


class Handler(http.server.BaseHTTPRequestHandler):
    reports = []

    def log_message(self, *_):
        pass

    def reply(self, status, body=b""):
        self.send_response(status)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        script = PAGES.get(self.path)
        self.reply(404) if script is None else self.reply(200, (PAGE % script).encode())

    def do_POST(self):
        self.reports.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.reply(200)


class Probe:
    def __init__(self, seat, origin):
        self.seat, self.origin = seat, origin
        self.shots = 0

    def open(self, path):
        navigate(self.seat, self.origin + path)
        self.wait_report({"loaded": path})

    def wait_report(self, expected):
        wait_for(lambda: expected in Handler.reports, f"{expected} in {Handler.reports}")

    def results(self):
        return [report for report in Handler.reports if "loaded" not in report]

    def wait_result(self, timeout=25):
        return wait_for(self.results, "the page reports a result", timeout)[-1]

    def bar(self):
        """The words above the page, right of the sidebar."""
        self.shots += 1
        image = self.seat.screenshot(f"shot-{self.shots}")
        area = (PAGE_X, 0, SCREEN_WIDTH - PAGE_X, TOP[3])
        return words(image, area, factor=3, psm=11)

    def asks(self, devices=None):
        text = "".join(word for word, *_ in self.bar())
        if devices is None:
            return "wantstouse" in text
        host = self.origin.removeprefix("http://")
        return f"{host}wantstouseyour{devices}" in text and "BlockAllow" in text

    def wait_question(self, devices):
        wait_for(lambda: self.asks(devices), f"the question for the {devices}")

    def answer(self, label):
        [place] = [(x, y) for word, x, y in self.bar() if word == label]
        self.seat.click(place[0] + 5, place[1])
        wait_for(lambda: not self.asks(), "the question is gone")


def allow_microphone(probe):
    probe.open("/microphone")
    probe.wait_question("microphone")
    assert not probe.results(), Handler.reports
    probe.answer("Allow")
    assert probe.wait_result()["tracks"] == ["audio:live"], Handler.reports


def allow_camera(probe):
    probe.open("/camera")
    probe.wait_question("camera")
    probe.answer("Allow")
    result = probe.wait_result()
    assert result["tracks"] == ["video:live"] and result["width"] > 0, result


def allow_both(probe):
    probe.open("/both")
    probe.wait_question("microphoneandcamera")
    probe.answer("Allow")
    assert probe.wait_result()["tracks"] == ["audio:live", "video:live"], Handler.reports


def block(probe):
    probe.open("/both")
    probe.wait_question("microphoneandcamera")
    probe.answer("Block")
    assert probe.wait_result() == {"error": "NotAllowedError"}, Handler.reports


def until_reload(probe):
    probe.open("/twice")
    probe.wait_question("microphone")
    probe.answer("Allow")
    wait_for(lambda: len(probe.results()) == 2, "the second request needs no answer")
    assert all(result["tracks"] == ["audio:live"] for result in probe.results()), Handler.reports
    probe.seat.key("r", ("ctrl",))
    probe.wait_question("microphone")


def navigation(probe):
    probe.open("/camera")
    probe.wait_question("camera")
    probe.open("/plain")
    wait_for(lambda: not probe.asks(), "the question is gone")


def background_tab(probe):
    probe.open("/later")
    probe.seat.key("t", ("ctrl",))
    time.sleep(6)
    assert not probe.asks() and not probe.results(), Handler.reports
    probe.seat.key("Tab", ("ctrl",))
    probe.wait_question("microphone")
    probe.answer("Allow")
    assert probe.wait_result()["tracks"] == ["audio:live"], Handler.reports


def private_window(probe):
    probe.seat.key("p", ("ctrl", "shift"))
    wait_for(lambda: len(probe.seat.window_ids("browser")) == 2, "the private window is open")
    time.sleep(2)
    allow_both(probe)


def screen(probe):
    probe.open("/screen")
    probe.seat.click(*page_point(500, 300))
    assert probe.wait_result() == {"error": "NotAllowedError"}, Handler.reports
    assert not probe.asks()


def call(probe):
    probe.open("/call")
    probe.wait_question("microphoneandcamera")
    probe.answer("Allow")
    wait_for(lambda: len(probe.results()) == 2, "the call reports a result", 40)
    result = probe.results()[-1]
    assert result.get("state") == "connected" and result["width"] > 0, Handler.reports
    assert result["received"] == ["audio:live", "video:live"], result


CASES = {
    "allow-microphone": allow_microphone,
    "allow-camera": allow_camera,
    "allow-both": allow_both,
    "block": block,
    "until-reload": until_reload,
    "navigation": navigation,
    "background-tab": background_tab,
    "private-window": private_window,
    "screen": screen,
    "call": call,
}


def run_case(binary, engine, out, origin, check):
    Handler.reports.clear()
    home = out / "home"
    home.mkdir(parents=True)
    env = {
        "HOME": str(home),
        "LD_LIBRARY_PATH": str(INSTALLED_ENGINE / "lib"),
        "BROWSER_MOCK_CAPTURE": "1",
        "PULSE_SERVER": "unix:/nonexistent",  # the mock microphone beeps
    }
    mount = ["bwrap", "--dev-bind", "/", "/", "--bind", str(engine), str(INSTALLED_ENGINE)]
    with Seat([*mount, binary], out, scale=1, env=env) as seat:
        seat.wait_for_window("browser")
        try:
            check(Probe(seat, origin))
        finally:
            seat.screenshot("final")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--engine", type=Path, default=INSTALLED_ENGINE)
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    failed = False
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        origin = f"http://127.0.0.1:{server.server_port}"
        for name, check in CASES.items():
            if args.case in (None, name):
                try:
                    out = args.out.resolve() / name
                    run_case(str(args.binary.resolve()), args.engine.resolve(), out, origin, check)
                    print(f"PASS {name}", flush=True)
                except (AssertionError, RuntimeError, ValueError) as error:
                    failed = True
                    print(f"FAIL {name}: {error}", flush=True)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
