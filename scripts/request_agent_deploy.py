"""Publish already staged browser artifacts and check the host broker result."""

import hashlib
import json
import sys
import time
from pathlib import Path

AGENT_ARTIFACTS = (
    "bin/browser",
    "bin/browser-security-key",
    "browser-tls/libgiognutls.so",
)
HALCYON_ARTIFACTS = (
    "bin/browser",
    "bin/browser-security-key",
    "browser-tls/libgiognutls.so",
    "halcyon/lib/libWPEWebKit-2.0.so.1",
    "halcyon/lib/libwpe_webgpu_native.so",
    "halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so",
    "halcyon/libexec/wpe-webkit-2.0/WPEWebProcess",
    "halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess",
    "halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess",
    "halcyon/share/wpe-webkit-2.0/inspector.gresource",
)
ARTIFACT_SETS = {"agent": AGENT_ARTIFACTS, "aso": HALCYON_ARTIFACTS}
TIMEOUTS = {"agent": 120, "aso": 300}
LABELS = {"agent": "Agent browser", "aso": "Halcyon browser"}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def deploy(
    stage, revision, timeout=120, artifacts=AGENT_ARTIFACTS, label="Agent browser"
):
    request = stage / "request.json"
    result = stage / "result.json"
    previous = result.read_bytes() if result.exists() else None
    hashes = {name: digest(stage / name) for name in artifacts}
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
                f"{label} deployment {report['status']}: {report.get('error', revision)}"
            )
        if report["installed"] != hashes:
            raise SystemExit(
                f"Installed {label.lower()} hashes differ from the deployment request"
            )
        print(f"{label} deployed: {revision}")
        return
    raise SystemExit(f"No fresh broker result for {revision} after {timeout}s")


if __name__ == "__main__":
    kind = sys.argv[3] if len(sys.argv) > 3 else "agent"
    deploy(
        Path(sys.argv[1]),
        sys.argv[2],
        timeout=TIMEOUTS[kind],
        artifacts=ARTIFACT_SETS[kind],
        label=LABELS[kind],
    )
