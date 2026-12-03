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


def check(engine_dir):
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
    with ThreadingHTTPServer(("127.0.0.1", 0), handler(results)) as server:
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
                    report["gpu_sandbox"] = check_engine_processes(
                        seat, binary, prefix, library, sentinel
                    )
                    print(json.dumps(report, sort_keys=True))
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine_dir", type=Path)
    check(parser.parse_args().engine_dir.resolve())
