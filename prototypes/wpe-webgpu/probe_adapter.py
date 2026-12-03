"""Probe page-level adapter discovery and optional unconfigured WebGPU canvases."""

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

SURFACE_JS = """
function exceptionName(operation) {
  try { operation(); return null; }
  catch (error) { return error.name; }
}

function probeSurface(createCanvas) {
  try {
    const canvas = createCanvas();
    const context = canvas.getContext('webgpu');
    const report = {gpuCanvasContext: typeof GPUCanvasContext === 'function'
                    && context instanceof GPUCanvasContext};
    if (!context) return report;
    report.canvasIdentity = context.canvas === canvas;
    report.sameContext = canvas.getContext('webgpu') === context;
    report.configurationBefore = context.getConfiguration() === null;
    report.textureBefore = exceptionName(() => context.getCurrentTexture());
    report.competing2d = canvas.getContext('2d') === null;
    context.unconfigure();
    report.configurationAfter = context.getConfiguration() === null;
    report.textureAfter = exceptionName(() => context.getCurrentTexture());
    return report;
  } catch (error) { return {error: String(error)}; }
}
"""

WORKER_JS = (
    SURFACE_JS
    + """
const capabilities = {
  offscreenCanvas: typeof OffscreenCanvas === 'function',
  gpuCanvasContext: typeof GPUCanvasContext === 'function',
  webgpu: !!navigator.gpu
};
const supported = capabilities.offscreenCanvas && capabilities.gpuCanvasContext;
postMessage({status: supported ? 'tested' : 'unsupported', capabilities,
             ...(supported ? {surface: probeSurface(() => new OffscreenCanvas(4, 4))} : {})});
"""
).encode()

PAGE_JS = """
class ProbeTimeout extends Error {}

async function bounded(promise, label, milliseconds) {
  let timer;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new ProbeTimeout(label + ' timeout')), milliseconds);
      })
    ]);
  } finally { clearTimeout(timer); }
}

async function probeDevice(adapter) {
  let request;
  try { request = adapter.requestDevice(); }
  catch (error) { return {outcome: 'threw', name: error.name}; }
  try {
    await bounded(request, 'device', 5000);
    return {outcome: 'resolved'};
  } catch (error) {
    if (error instanceof ProbeTimeout) return {outcome: 'timeout'};
    return {outcome: 'rejected', name: error.name};
  }
}

async function probeWorker() {
  if (typeof Worker !== 'function') return {status: 'unavailable'};
  let worker;
  try {
    worker = new Worker('/worker.js');
    return await bounded(new Promise((resolve, reject) => {
      worker.onmessage = event => resolve(event.data);
      worker.onerror = event => reject(Error(event.message || 'worker error'));
      worker.onmessageerror = () => reject(Error('worker message error'));
    }), 'worker', 5000);
  } catch (error) { return {status: 'error', error: String(error)}; }
  finally { if (worker) worker.terminate(); }
}

(async () => {
  const result = {};
  try {
    if (!navigator.gpu) throw Error('WebGPU unavailable');
    const adapter = await bounded(navigator.gpu.requestAdapter(), 'adapter', 15000);
    if (!adapter) throw Error('no adapter');
    result.maxTextureDimension2D = adapter.limits.maxTextureDimension2D;
    result.maxBufferSize = adapter.limits.maxBufferSize;
    if (CANVAS_MODE) {
      result.htmlCanvas = probeSurface(() => document.body.appendChild(document.createElement('canvas')));
      result.offscreenCanvas = probeSurface(() => new OffscreenCanvas(4, 4));
      [result.requestDevice, result.worker] = await Promise.all([
        probeDevice(adapter), probeWorker()
      ]);
    }
  } catch (error) { result.error = String(error); }
  document.querySelector('output').textContent = JSON.stringify(result);
  await fetch('/result', {method: 'POST', body: JSON.stringify(result)});
})();
"""


def page(canvas):
    mode = json.dumps(canvas)
    return (
        "<!doctype html><title>WPE GPU adapter probe</title><output>Starting</output>"
        f"<script>const CANVAS_MODE = {mode};\n{SURFACE_JS}{PAGE_JS}</script>"
    ).encode()


def handler(results, canvas=False):
    payload = page(canvas)

    class Probe(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/":
                body = payload
                content_type = "text/html; charset=utf-8"
            elif canvas and self.path == "/worker.js":
                body = WORKER_JS
                content_type = "text/javascript; charset=utf-8"
            else:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", content_type)
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            if self.path != "/result":
                self.send_error(404)
                return
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= (8192 if canvas else 1024):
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


def check_gpu_sandbox(proc, browser_proc, sentinel):
    namespaces = {}
    for name in ("mnt", "pid", "net"):
        gpu_ns = (proc / "ns" / name).readlink()
        browser_ns = (browser_proc / "ns" / name).readlink()
        if gpu_ns == browser_ns:
            raise RuntimeError(f"GPU process {proc.name} shares UI {name} namespace")
        namespaces[name] = {"gpu": str(gpu_ns), "ui": str(browser_ns)}

    status = dict(
        line.split(":", 1) for line in (proc / "status").read_text().splitlines()
    )
    seccomp = int(status["Seccomp"])
    filters = int(status["Seccomp_filters"])
    no_new_privs = int(status["NoNewPrivs"])
    if seccomp != 2 or filters < 1 or no_new_privs != 1:
        raise RuntimeError(
            f"GPU process {proc.name} is not confined: "
            f"Seccomp={seccomp}, Seccomp_filters={filters}, NoNewPrivs={no_new_privs}"
        )

    # Listing must succeed; an inaccessible /proc/PID/root is not proof that
    # a device or the private profile is hidden from the GPU process.
    root = proc / "root"
    devices = sorted(entry.name for entry in (root / "dev/dri").iterdir())
    render_nodes = [name for name in devices if name.startswith("renderD")]
    if any(name.startswith("card") for name in devices) or not render_nodes:
        raise RuntimeError(
            f"GPU process {proc.name} has unexpected DRI nodes: {devices}"
        )

    relative_sentinel = sentinel.relative_to("/")
    try:
        (root / relative_sentinel).stat()
    except (FileNotFoundError, PermissionError):
        pass
    else:
        raise RuntimeError(f"GPU process {proc.name} can see private profile sentinel")

    # A disappearing process could also make the sentinel lookup return ENOENT.
    if str((proc / "ns/mnt").readlink()) != namespaces["mnt"]["gpu"]:
        raise RuntimeError(
            f"GPU process {proc.name} changed mount namespace during inspection"
        )

    return {
        "pid": int(proc.name),
        "namespaces": namespaces,
        "Seccomp": seccomp,
        "Seccomp_filters": filters,
        "NoNewPrivs": no_new_privs,
        "profile_sentinel_hidden": True,
        "render_nodes": render_nodes,
        "primary_nodes": [],
    }


def check_engine_processes(seat, binary, prefix, library, sentinel):
    browser = find_app(seat, str(binary))
    required = {
        binary,
        *(
            prefix / "libexec/wpe-webkit-2.0" / f"WPE{name}Process"
            for name in ("Web", "Network", "GPU")
        ),
    }
    browser_proc = Path("/proc") / str(browser)
    if (
        browser_proc / "root" / sentinel.relative_to("/")
    ).read_bytes() != sentinel.read_bytes():
        raise RuntimeError("private profile sentinel is not visible to the UI process")

    gpu_executable = prefix / "libexec/wpe-webkit-2.0/WPEGPUProcess"
    seen = set()
    gpu_reports = []
    for pid, name in process_tree(browser).items():
        proc = Path("/proc") / str(pid)
        is_gpu = name == gpu_executable.name
        try:
            executable = (proc / "exe").readlink()
            is_gpu = is_gpu or executable.name == gpu_executable.name
            if is_gpu and executable != gpu_executable:
                raise RuntimeError(f"GPU process {pid} is not from the isolated engine")
            if executable not in required:
                continue
            maps = (proc / "maps").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            if is_gpu:
                raise RuntimeError(f"GPU process {pid} exited during inspection")
            continue
        if not any(line.split(maxsplit=5)[-1] == str(library) for line in maps):
            if is_gpu:
                raise RuntimeError(
                    f"GPU process {pid} did not map the prototype library"
                )
            continue
        seen.add(executable)
        if is_gpu:
            gpu_reports.append(check_gpu_sandbox(proc, browser_proc, sentinel))
    if seen != required or not gpu_reports:
        raise RuntimeError(
            f"did not verify the prototype library in: {required - seen}"
        )
    return gpu_reports


SURFACE_EXPECTED = {
    "gpuCanvasContext": True,
    "canvasIdentity": True,
    "sameContext": True,
    "configurationBefore": True,
    "textureBefore": "InvalidStateError",
    "competing2d": True,
    "configurationAfter": True,
    "textureAfter": "InvalidStateError",
}


def require_surface(report, label):
    if report != SURFACE_EXPECTED:
        raise RuntimeError(f"{label} surface check failed: {report}")


def require_worker(report):
    if report == {"status": "unavailable"}:
        return
    capabilities = report.get("capabilities", {})
    if set(capabilities) != {"offscreenCanvas", "gpuCanvasContext", "webgpu"} or any(
        type(value) is not bool for value in capabilities.values()
    ):
        raise RuntimeError(f"worker capability check failed: {report}")
    supported = capabilities["offscreenCanvas"] and capabilities["gpuCanvasContext"]
    if not supported and report.get("status") == "unsupported":
        return
    if not supported or report.get("status") != "tested":
        raise RuntimeError(f"worker check failed: {report}")
    require_surface(report.get("surface"), "worker OffscreenCanvas")


def require_page(report, canvas):
    if (
        report.get("error")
        or report.get("maxTextureDimension2D", 0) <= 0
        or report.get("maxBufferSize", 0) <= 0
    ):
        raise RuntimeError(f"page did not obtain adapter limits: {report}")
    if canvas:
        require_surface(report.get("htmlCanvas"), "HTMLCanvasElement")
        require_surface(report.get("offscreenCanvas"), "OffscreenCanvas")
        require_worker(report.get("worker", {}))
        if report.get("requestDevice") != {
            "outcome": "rejected",
            "name": "OperationError",
        }:
            raise RuntimeError(
                f"unexpected requestDevice result: {report.get('requestDevice')}"
            )


def collect_report(engine_dir, canvas, report):
    # The installed prefix is private to this experiment. Never search system
    # paths for a missing test subprocess or library.
    prefix = engine_dir / "prefix"
    libdir = prefix / "lib"
    library = require_file(libdir / "libWPEWebKit-2.0.so.1")
    require_file(libdir / "libwpe_webgpu_native.so")
    for process in ("Web", "GPU", "Network"):
        require_file(prefix / "libexec/wpe-webkit-2.0" / f"WPE{process}Process")
    binary = require_file(ROOT / "target/release/browser")
    results = Queue()
    with ThreadingHTTPServer(("127.0.0.1", 0), handler(results, canvas)) as server:
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            with TemporaryDirectory(dir=engine_dir, prefix="adapter-seat-") as profile:
                out = Path(profile)
                sentinel = out / "private-profile-sentinel"
                sentinel.write_bytes(b"WPE sandbox probe sentinel\n")
                with Seat(
                    ["/usr/bin/env", f"LD_LIBRARY_PATH={libdir}", str(binary)],
                    out,
                    scale=1,
                    env={"HOME": profile},
                ) as seat:
                    seat.wait_for_window("browser", timeout=45)
                    navigate(seat, f"http://127.0.0.1:{server.server_port}/")
                    try:
                        report.update(results.get(timeout=30))
                    except Empty as exc:
                        raise RuntimeError(
                            "no page result: " + (out / "app.log").read_text()[-3000:]
                        ) from exc
                    require_page(report, canvas)
                    report["gpu_sandbox"] = check_engine_processes(
                        seat, binary, prefix, library, sentinel
                    )
        finally:
            server.shutdown()
            worker.join()


def check(engine_dir, canvas=False, output=None):
    report = {}
    try:
        collect_report(engine_dir, canvas, report)
    except Exception as exc:
        report["probe_error"] = str(exc)
        raise
    finally:
        result = json.dumps(report, sort_keys=True)
        if output is not None:
            output.write_text(result + "\n")
        print(result, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine_dir", type=Path)
    parser.add_argument(
        "--canvas", action="store_true", help="require unconfigured page canvases"
    )
    parser.add_argument(
        "--output", type=Path, help="also save the JSON report to this file"
    )
    args = parser.parse_args()
    check(args.engine_dir.resolve(), args.canvas, args.output)
