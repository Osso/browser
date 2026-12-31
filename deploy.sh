#!/usr/bin/python3 -I
"""Build immutable Browser release trees and select them through Release Manager."""

import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CLIENT = "/opt/release-manager/bin/release-manager"
HOSTS = {"desktop": "aso", "agent": "agent-server"}
COMMON = {
    "bin/browser": 0o755,
    "bin/browser-security-key": 0o755,
    "bin/osso-engine": 0o755,
    "browser-tls/libgiognutls.so": 0o644,
}
DESKTOP = {
    **COMMON,
    "halcyon/lib/libWPEWebKit-2.0.so.1": 0o644,
    "halcyon/lib/libwpe_webgpu_native.so": 0o644,
    "halcyon/lib/librice-io.so.0": 0o644,
    "halcyon/lib/librice-proto.so.0": 0o644,
    "halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so": 0o644,
    "halcyon/libexec/wpe-webkit-2.0/WPEWebProcess": 0o755,
    "halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess": 0o755,
    "halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess": 0o755,
    "halcyon/share/wpe-webkit-2.0/inspector.gresource": 0o644,
}
# The stripped program of osso-engine commit eac2e02, built on its own server.
OSSO_ENGINE = "target/osso-engine"
OSSO_ENGINE_SHA256 = "f1c94d3e63c74030651ecf5ba65cb68bcfbc887d147623a6ca5178c20d476844"
USAGE = "Usage: deploy.sh build|stage|deploy|status desktop|agent OR deploy.sh activate|rollback desktop|agent sha256:DIGEST"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def clean_revision():
    require(
        not git("status", "--porcelain", "--untracked-files=all"),
        "Commit changes before building or staging",
    )
    return git("rev-parse", "HEAD")


def check_tree(tree, files):
    expected = {tree / name: stat.S_IFREG | mode for name, mode in files.items()}
    for name in files:
        for parent in Path(name).parents:
            expected[tree / parent] = stat.S_IFDIR | 0o755
    require(
        {tree, *tree.rglob("*")} == expected.keys(),
        f"Unexpected release contents: {tree}",
    )
    for path, mode in expected.items():
        require(
            path.lstat().st_mode == mode, f"Invalid file type or permissions: {path}"
        )


def build(variant, tree, revision, files):
    require(
        not tree.exists() and not tree.is_symlink(), f"Release already exists: {tree}"
    )
    target = ROOT / "target"
    engine = ROOT / OSSO_ENGINE
    require(
        hashlib.sha256(engine.read_bytes()).hexdigest() == OSSO_ENGINE_SHA256,
        f"Not the recorded osso-engine: {engine}",
    )
    image = target / "halcyon-engine/image/home/osso/.local/libexec/browser"
    cargo = ["cargo", "build", "--release", "--locked", "--bins"]
    if variant == "agent":
        target /= "agent"
        cargo.append("--no-default-features")
    subprocess.run([*cargo, "--target-dir", target], cwd=ROOT, check=True)
    subprocess.run(
        ["python3", "scripts/build_browser_tls.py", "--target-dir", target],
        cwd=ROOT,
        check=True,
    )
    tree.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=tree.parent) as directory:
        output = Path(directory)
        for name, mode in files.items():
            if name == "bin/osso-engine":
                source = engine
            elif name.startswith("bin/"):
                source = target / "release" / Path(name).name
            elif name.startswith("halcyon/"):
                source = image / name
            else:
                source = target / name
            destination = output / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)
            destination.chmod(mode)
        for path in [output, *output.rglob("*")]:
            if path.is_dir():
                path.chmod(0o755)
        check_tree(output, files)
        require(clean_revision() == revision, "Revision changed during build")
        output.rename(tree)
    print("tree", tree)


def client_env():
    env = dict(
        os.environ,
        RM_URL="https://releases.localdomain:9443",
        SSL_CERT_FILE="/etc/release-manager/nas-ca.pem",
    )
    env.pop("RM_EXPECT_DIGEST", None)
    return env


def job(variant, action, digest=None):
    args = [
        "run",
        f"action=app.{action}",
        f"hostId={HOSTS[variant]}",
        f"appId=browser-{variant}",
    ]
    if digest:
        args.append("releaseDigest=" + digest)
    process = subprocess.run(
        [CLIENT, "client", *args],
        env=client_env(),
        capture_output=True,
        text=True,
        check=False,
    )
    # A completed job has terminal JSON. A failed poll reports its ID only on stderr.
    if process.stdout:
        print(process.stdout, end="", flush=True)
    if process.returncode or not process.stdout:
        raise SystemExit(
            f"{process.stderr.rstrip()}\n{action} failed; check controller history before any further action"
        )
    result = json.loads(process.stdout)
    reply = result["output"]
    require(
        result["state"] == "succeeded" and reply.get("ok") is True,
        f"{action} failed: {reply}",
    )
    return reply["output"]


def stage(variant, tree, revision, files):
    check_tree(tree, files)
    metadata = (tree, revision, "1", git("log", "-1", "--format=%s", revision))
    env = client_env()
    manifest = subprocess.check_output(
        [CLIENT, "client", "manifest", *metadata], env=env
    )
    digest = "sha256:" + hashlib.sha256(manifest).hexdigest()
    print("digest", digest, flush=True)
    published = subprocess.check_output(
        [CLIENT, "client", "publish", HOSTS[variant], f"browser-{variant}", *metadata],
        env=dict(env, RM_EXPECT_DIGEST=digest),
    )
    require(published.decode().strip() == digest, "Published digest mismatch")
    print("published", digest, flush=True)
    job(variant, "stage", digest)
    return digest


def select(variant, action, digest):
    job(variant, action, digest)
    status = job(variant, "status")
    require(
        status["requested"] == status["installed"] == status["running"] == digest
        and status["health"] == "healthy"
        and status["diagnostic"] is None,
        "Requested release is not installed, running and healthy",
    )


def main(args):
    require(len(args) >= 2 and args[1] in HOSTS, USAGE)
    action, variant, *rest = args
    if action in ("build", "stage", "deploy") and not rest:
        revision = clean_revision()
        print("revision", revision, flush=True)
        tree = ROOT / "target/rm" / f"browser-{variant}-{revision}"
        files = DESKTOP if variant == "desktop" else COMMON
        if action == "build":
            build(variant, tree, revision, files)
            return
        digest = stage(variant, tree, revision, files)
        if action == "deploy":
            select(variant, "activate", digest)
    elif action == "status" and not rest:
        job(variant, action)
    elif action in ("activate", "rollback") and len(rest) == 1:
        digest = rest[0]
        require(re.fullmatch(r"sha256:[0-9a-f]{64}", digest), USAGE)
        select(variant, action, digest)
    else:
        raise SystemExit(USAGE)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except subprocess.CalledProcessError as error:
        sys.exit(error.output.decode() if error.output else str(error))
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(str(error))
