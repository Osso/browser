"""A frame of another site that stores a Blob in IndexedDB must not write to the working directory.

Its database lives only in memory. Runs in a private seat. Usage:
frame_blob_check.py OUT [--binary PATH]
"""

import argparse
import json
import os
from pathlib import Path

from agent_tab_sleep_check import PREFS
from background_tab_check import Signer, wait_for
from seat import TARGET, RangeHandler, Seat, serve_fixtures
from tab_owner_check import Sessions

TOP = """<!doctype html><title>Waiting</title><iframe id=frame></iframe>
<script>
  addEventListener('message', event => { document.title = event.data; });
  frame.src = `http://localhost:${location.port}/frame.html`;
</script>"""
FRAME = """<!doctype html><script>
  const store = (value, key) => new Promise(resolve => {
    const opening = indexedDB.open('blobs-' + key, 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore('store');
    opening.onerror = () => resolve('no database');
    opening.onsuccess = () => {
      const change = opening.result.transaction('store', 'readwrite');
      change.oncomplete = () => resolve('stored');
      change.onabort = () => resolve('refused');
      change.objectStore('store').put(value, key);
    };
  });
  (async () => {
    const text = await store('text', 'text');
    const blob = await store(new Blob(['content']), 'blob');
    parent.postMessage(`Text ${text}, blob ${blob}`, '*');
  })();
</script>"""


def check(out, binary):
    web, work = out / "web", out / "work"
    web.mkdir(parents=True)
    work.mkdir()
    (web / "top.html").write_text(TOP)
    (web / "frame.html").write_text(FRAME)
    signer = Signer(out, out / "config")
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(PREFS)
    # The browser and its network process inherit the working directory.
    os.chdir(work)
    with (
        serve_fixtures(web, handler=RangeHandler) as server,
        Seat([str(binary)], out, renderer="gles2", scale=1) as seat,
    ):
        sessions = Sessions(seat.runtime / "browser/shared-tab.sock", signer)
        url = f"http://127.0.0.1:{server.server_port}/top.html"
        tab = json.loads(sessions.call("a", "new", 0, url))["id"]
        title = wait_for(
            lambda: sessions.call("a", "title", tab),
            lambda title: title.startswith("Text"),
            "the frame did not report",
        )
    files = [path.name for path in work.iterdir()]
    print(f"{title}; files in the working directory: {files}", flush=True)
    assert not files, "the frame wrote to the working directory"
    assert title == "Text stored, blob refused", title
    print("PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()
