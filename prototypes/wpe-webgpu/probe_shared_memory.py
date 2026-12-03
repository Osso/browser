"""Check page and dedicated-worker shared memory in a disposable WPE browser.

Run with the private engine directory (e.g. target/halcyon-engine).
By default, check both the stock and prototype engine without feature overrides.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Empty, Queue
import re
import sys
from tempfile import TemporaryDirectory
from threading import Thread

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from links_check import navigate
from perf import find_app, process_tree
from seat import Seat

CONTEXT = """
function context() {
  return {secure: self.isSecureContext, isolated: self.crossOriginIsolated,
          sab: typeof self.SharedArrayBuffer, origin: self.location.origin};
}
"""

WORKER = (
    CONTEXT
    + """
self.onmessage = ({data}) => {
  try {
    const state = context();
    const result = {state};
    if (data.buffer) {
      if (state.secure !== true || state.isolated !== true || state.sab !== 'function')
        throw Error('worker not isolated');
      const values = new Int32Array(data.buffer);
      result.previous = Atomics.add(values, 1, 17);
      result.readback = Array.from(values);
    }
    self.postMessage(result);
  } catch (error) {
    self.postMessage({state: context(), error: String(error)});
  }
};
"""
)

PAGE = (
    """<!doctype html><title>WPE shared memory probe</title><output>Starting</output>
<script>
"""
    + CONTEXT
    + """
function exchange(worker, message) {
  let timer;
  return new Promise((resolve, reject) => {
    worker.onmessage = event => resolve(event.data);
    worker.onerror = event => reject(Error(event.message || 'worker error'));
    worker.onmessageerror = () => reject(Error('worker message error'));
    timer = setTimeout(() => reject(Error('worker timeout')), 5000);
    worker.postMessage(message);
  }).finally(() => clearTimeout(timer));
}
function canShare(state) {
  return state.secure === true && state.isolated === true &&
         state.sab === 'function' && state.origin === location.origin;
}
(async () => {
  const result = {page: context(), path: location.pathname};
  let worker;
  try {
    worker = new Worker(location.pathname + '/worker.js');
    result.worker = await exchange(worker, {});
    // Do not send a shared buffer until both contexts report real isolation.
    if (location.pathname.startsWith('/isolated/') && canShare(result.page) &&
        !result.worker.error && canShare(result.worker.state)) {
      const buffer = new SharedArrayBuffer(12);
      const values = new Int32Array(buffer);
      values.set([3, 11, -7]);
      result.before = Array.from(values);
      result.worker = await exchange(worker, {buffer});
      result.after = [0, 1, 2].map(i => Atomics.load(values, i));
    }
  } catch (error) {
    result.error = String(error);
  } finally {
    if (worker) worker.terminate();
  }
  document.querySelector('output').textContent = JSON.stringify(result);
  await fetch(location.pathname + '/result', {
    method: 'POST', body: JSON.stringify(result)
  });
})();
</script>"""
)

ROUTE = re.compile(r"/(ordinary|isolated)/([a-z-]+)(/worker\.js|/result)?")


@contextmanager
def fixture():
    results = Queue()

    class Handler(BaseHTTPRequestHandler):
        def setup(self):
            super().setup()
            self.connection.settimeout(5)

        def do_GET(self):
            match = ROUTE.fullmatch(self.path)
            if not match or match[3] == "/result":
                self.send_error(404)
                return
            worker = match[3] == "/worker.js"
            body = (WORKER if worker else PAGE).encode()
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            if match[1] == "isolated":
                self.send_header("Cross-Origin-Opener-Policy", "same-origin")
                self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
            self.send_header(
                "Content-Type",
                "text/javascript" if worker else "text/html; charset=utf-8",
            )
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            match = ROUTE.fullmatch(self.path)
            if not match or match[3] != "/result":
                self.send_error(404)
                return
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= 4096:
                    raise ValueError("invalid result length")
                report = json.loads(self.rfile.read(size))
            except ValueError:
                self.send_error(400)
                return
            results.put((self.path.removesuffix("/result"), report))
            self.send_response(204)
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", results
        finally:
            server.shutdown()
            thread.join()


def validate(report, origin, path, isolated):
    state = {
        "secure": True,
        "isolated": isolated,
        "sab": "function" if isolated else "undefined",
        "origin": origin,
    }
    expected = {"page": state, "path": path, "worker": {"state": state}}
    if isolated:
        expected.update(before=[3, 11, -7], after=[3, 28, -7])
        expected["worker"].update(previous=11, readback=[3, 28, -7])
    if report != expected:
        raise RuntimeError(f"expected {json.dumps(expected, sort_keys=True)}")


def require_sandbox(proc, browser):
    for name in ("mnt", "pid"):
        if (proc / "ns" / name).readlink() == (browser / "ns" / name).readlink():
            raise RuntimeError(f"Web process {proc.name} shares UI {name} namespace")
    status = dict(
        line.split(":", 1) for line in (proc / "status").read_text().splitlines()
    )
    if (
        int(status["Seccomp"]) != 2
        or int(status["Seccomp_filters"]) < 1
        or int(status["NoNewPrivs"]) != 1
    ):
        raise RuntimeError(f"Web process {proc.name} is not sandboxed")


def check_engine(seat, binary, library, web_process):
    browser = Path("/proc") / str(find_app(seat, str(binary)))
    required = {binary, web_process}
    seen = set()
    for pid, name in process_tree(int(browser.name)).items():
        if pid != int(browser.name) and name != "WPEWebProcess":
            continue
        proc = Path("/proc") / str(pid)
        try:
            executable = (proc / "exe").readlink()
            maps = (proc / "maps").read_text().splitlines()
        except FileNotFoundError:
            continue
        if executable not in required:
            raise RuntimeError(f"unexpected engine executable: {executable}")
        if not any(line.split(maxsplit=5)[-1] == str(library) for line in maps):
            raise RuntimeError(f"process {pid} did not map {library}")
        if executable == web_process:
            require_sandbox(proc, browser)
        seen.add(executable)
    if seen != required:
        raise RuntimeError(f"did not verify engine processes: {required - seen}")


def check_page(seat, origin, results, path):
    navigate(seat, origin + path)
    try:
        received_path, report = results.get(timeout=15)
    except Empty as exc:
        log = (seat.out / "app.log").read_text(errors="replace")
        raise RuntimeError(f"no result for {path}; browser log: {log[-3000:]}") from exc
    if received_path != path:
        raise RuntimeError(f"expected result for {path}, received {received_path}")
    print(json.dumps(report, sort_keys=True), flush=True)
    validate(report, origin, path, path.startswith("/isolated/"))


def check(label, binary, library, web_process, libdir):
    for path in (binary, library, web_process):
        if not path.is_file():
            raise RuntimeError(f"missing {path}")
    command = [str(binary)]
    if libdir is not None:
        command = ["/usr/bin/env", f"LD_LIBRARY_PATH={libdir}", *command]
    failures = []
    with (
        fixture() as (origin, results),
        fixture() as (reset_origin, reset_results),
        TemporaryDirectory(prefix="shared-memory-seat-") as profile,
        Seat(command, Path(profile), env={"HOME": profile}, scale=1) as seat,
    ):
        seat.wait_for_window("browser", timeout=20)
        # Check both transitions out of isolation: staying on the same origin
        # must clear the capability just as navigating to another origin does.
        for url, queue, path in (
            (origin, results, "/ordinary/initial"),
            (origin, results, "/isolated/positive"),
            (origin, results, "/ordinary/same-origin-reset"),
            (origin, results, "/isolated/reenter"),
            (reset_origin, reset_results, "/ordinary/reset"),
        ):
            passed = False
            try:
                check_page(seat, url, queue, path)
                passed = True
            except RuntimeError as error:
                failures.append(f"{path}: {error}")
            check_engine(seat, binary, library, web_process)
            if passed:
                print(
                    f"PASS {label} {path} (engine and web sandbox verified)", flush=True
                )
    if failures:
        raise RuntimeError("\n".join(failures))
    print(f"PASS {label}: page and worker exposure, shared update, navigation reset")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine_dir", type=Path)
    parser.add_argument(
        "--engine", choices=("stock", "prototype", "both"), default="both"
    )
    args = parser.parse_args()
    overrides = [
        name for name in os.environ if name.startswith(("WEBKIT_", "JSC_", "LD_"))
    ]
    if overrides:
        parser.error(
            f"remove inherited engine overrides: {', '.join(sorted(overrides))}"
        )
    prefix = args.engine_dir.resolve() / "prefix"
    binary = (ROOT / "target/release/browser").resolve()
    engines = {
        "stock": (
            Path("/usr/lib"),
            Path("/usr/lib/wpe-webkit-2.0/WPEWebProcess"),
            None,
        ),
        "prototype": (
            prefix / "lib",
            prefix / "libexec/wpe-webkit-2.0/WPEWebProcess",
            prefix / "lib",
        ),
    }
    failed = False
    for label, (lib, web, libdir) in engines.items():
        if args.engine not in (label, "both"):
            continue
        print(f"Checking {label}", flush=True)
        try:
            check(
                label,
                binary,
                (lib / "libWPEWebKit-2.0.so.1").resolve(),
                web.resolve(),
                libdir,
            )
        except (RuntimeError, OSError) as error:
            print(f"FAIL {label}: {error}", file=sys.stderr, flush=True)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
