"""Prove page-level adapter discovery in the isolated engine, not native wgpu alone."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from queue import Empty, Queue
import sys
from tempfile import TemporaryDirectory
from threading import Thread

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from links_check import navigate
from perf import find_app, process_tree
from seat import Seat

PAGE = b"""<!doctype html><title>WPE GPU adapter probe</title><output>Starting</output>
<script>
(async () => {
  let result;
  try {
    if (!navigator.gpu) throw Error('WebGPU unavailable');
    const adapter = await Promise.race([
      navigator.gpu.requestAdapter(),
      new Promise((_, reject) => setTimeout(() => reject(Error('adapter timeout')), 15000))
    ]);
    if (!adapter) throw Error('no adapter');
    result = {maxTextureDimension2D: adapter.limits.maxTextureDimension2D,
              maxBufferSize: adapter.limits.maxBufferSize};
  } catch (error) { result = {error: String(error)}; }
  document.querySelector('output').textContent = JSON.stringify(result);
  await fetch('/result', {method: 'POST', body: JSON.stringify(result)});
})();</script>"""


def handler(results):
    class Probe(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(PAGE)

        def do_POST(self):
            if self.path != "/result":
                self.send_error(404)
                return
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= 1024:
                self.send_error(400)
                return
            results.put(json.loads(self.rfile.read(size)))
            self.send_response(204)
            self.end_headers()

    return Probe


def require_file(path):
    if not path.is_file():
        raise FileNotFoundError(path)
    return path.resolve()


def check_engine_processes(seat, binary, prefix, library):
    browser = find_app(seat, str(binary))
    required = {
        binary,
        *(
            prefix / "libexec/wpe-webkit-2.0" / f"WPE{name}Process"
            for name in ("Web", "Network", "GPU")
        ),
    }
    seen = set()
    for pid in process_tree(browser):
        proc = Path("/proc") / str(pid)
        try:
            executable = (proc / "exe").readlink()
            if executable not in required:
                continue
            maps = (proc / "maps").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            continue
        if any(line.split(maxsplit=5)[-1] == str(library) for line in maps):
            seen.add(executable)
    if seen != required:
        raise RuntimeError(
            f"did not verify the prototype library in: {required - seen}"
        )


def check(engine_dir):
    # The installed prefix is private to this experiment. Never search system
    # paths for a missing test subprocess or library.
    prefix = engine_dir / "prefix"
    libdir = prefix / "lib"
    native = engine_dir / "native/debug"
    library = require_file(libdir / "libWPEWebKit-2.0.so.1")
    require_file(native / "libwpe_webgpu_native.so")
    for process in ("Web", "GPU", "Network"):
        require_file(prefix / "libexec/wpe-webkit-2.0" / f"WPE{process}Process")
    binary = require_file(ROOT / "target/release/browser")
    results = Queue()
    with ThreadingHTTPServer(("127.0.0.1", 0), handler(results)) as server:
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            with TemporaryDirectory(dir=engine_dir, prefix="adapter-seat-") as profile:
                out = Path(profile)
                with Seat(
                    ["/usr/bin/env", f"LD_LIBRARY_PATH={libdir}:{native}", str(binary)],
                    out,
                    scale=1,
                    env={"HOME": profile},
                ) as seat:
                    seat.wait_for_window("browser", timeout=45)
                    navigate(seat, f"http://127.0.0.1:{server.server_port}/")
                    try:
                        report = results.get(timeout=30)
                    except Empty as exc:
                        raise RuntimeError(
                            "no page result: " + (out / "app.log").read_text()[-3000:]
                        ) from exc
                    if (
                        report.get("maxTextureDimension2D", 0) <= 0
                        or report.get("maxBufferSize", 0) <= 0
                    ):
                        raise RuntimeError(
                            f"page did not obtain adapter limits: {report}"
                        )
                    check_engine_processes(seat, binary, prefix, library)
                    print(json.dumps(report, sort_keys=True))
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine_dir", type=Path)
    check(parser.parse_args().engine_dir.resolve())
