"""Publish already staged Agent Browser artifacts and check the host broker result."""

import hashlib
import json
import sys
import time
from pathlib import Path

ARTIFACTS = ("bin/browser", "bin/browser-security-key", "browser-tls/libgiognutls.so")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def deploy(stage, revision, timeout=120):
    request = stage / "request.json"
    result = stage / "result.json"
    previous = result.read_bytes() if result.exists() else None
    hashes = {name: digest(stage / name) for name in ARTIFACTS}
    temporary = stage / ".request.tmp"
    temporary.write_text(json.dumps({"rev": revision, "sha256": hashes}) + "\n")
    temporary.chmod(0o644)
    temporary.replace(request)

    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        time.sleep(0.25)
        if not result.exists() or (raw := result.read_bytes()) == previous:
            continue
        report = json.loads(raw)
        if report.get("rev") != revision:
            continue
        if report["status"] != "deployed":
            raise SystemExit(
                f"Agent deployment {report['status']}: {report.get('error', revision)}"
            )
        if report["installed"] != hashes:
            raise SystemExit(
                "Installed agent hashes differ from the deployment request"
            )
        print(f"Agent browser deployed: {revision}")
        return
    raise SystemExit(f"No fresh broker result for {revision} after {timeout}s")


if __name__ == "__main__":
    deploy(Path(sys.argv[1]), sys.argv[2])
