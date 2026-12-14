"""Failed release and TLS module builds must not replace the running browser."""

import hashlib
import json
import os
import shutil
import stat
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from request_agent_deploy import (
    ARTIFACT_SETS,
    HALCYON_ARTIFACTS,
    TIMEOUTS,
    deploy,
)


class DeployTest(unittest.TestCase):
    def test_build_failure_preserves_running_service(self):
        self.assert_build_failure("cargo", 42)

    def test_tls_build_failure_preserves_running_service(self):
        self.assert_build_failure("python3", 43)

    def assert_build_failure(self, failing_command, exit_code):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            script = root / "deploy.sh"
            shutil.copy(Path(__file__).resolve().parents[1] / "deploy.sh", script)
            for name in ("cargo", "python3", "install", "systemctl", "systemd-run"):
                executable = root / name
                if name == failing_command:
                    body = f"exit {exit_code}\n"
                elif name in ("cargo", "python3"):
                    body = "exit 0\n"
                else:
                    body = 'touch "$MUTATED"\n'
                executable.write_text("#!/bin/sh\n" + body)
                executable.chmod(0o755)
            marker = root / "changed"
            env = dict(
                os.environ, PATH=f"{root}:{os.environ['PATH']}", MUTATED=str(marker)
            )
            result = subprocess.run([script], env=env, check=False)
            self.assertEqual(result.returncode, exit_code)
            self.assertFalse(marker.exists())


class AgentDeployTest(unittest.TestCase):
    def test_managed_deployment(self):
        repo = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stage = root / ".deploy-agent"
            stage.mkdir()
            shutil.copy(repo / "deploy.sh", root)
            (root / "scripts").mkdir()
            shutil.copy(repo / "scripts/request_agent_deploy.py", root / "scripts")
            (root / "scripts/build_browser_tls.py").touch()
            for tool, command in [("cargo", "exit 0"), ("git", "echo abcdef")]:
                stub = root / tool
                stub.write_text(f"#!/bin/sh\n{command}\n")
                stub.chmod(0o755)
            artifacts = [
                "bin/browser",
                "bin/browser-security-key",
                "browser-tls/libgiognutls.so",
            ]
            for name in artifacts:
                path = root / "target/agent" / name.replace("bin/", "release/")
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(name.encode())
            env = dict(
                os.environ,
                HOME=tmp,
                XDG_CONFIG_HOME=f"{tmp}/.config",
                PATH=f"{tmp}:{os.environ['PATH']}",
            )
            for status in ["deployed", "refused", "rolled-back", "mismatch"]:
                with self.subTest(status=status):
                    self.check_request(root, stage, env, artifacts, status)
            self.assertFalse((root / ".local").exists())
            self.assertFalse((root / ".config").exists())

    def check_request(self, root, stage, env, artifacts, status):
        expected = {
            name: hashlib.sha256(name.encode()).hexdigest() for name in artifacts
        }
        result = stage / "result.json"
        result.write_text(
            json.dumps({"status": "deployed", "rev": "abcdef", "installed": expected})
        )
        with subprocess.Popen(
            [root / "deploy.sh", "--agent"], env=env, stderr=subprocess.PIPE
        ) as proc:
            try:
                request = stage / "request.json"
                deadline = time.monotonic() + 5
                while (
                    not request.exists()
                    and time.monotonic() < deadline
                    and proc.poll() is None
                ):
                    time.sleep(0.02)
                self.assertEqual(
                    json.loads(request.read_text()),
                    {"rev": "abcdef", "sha256": expected},
                )
                request.unlink()
                for name in artifacts:
                    self.assertEqual((stage / name).read_bytes(), name.encode())
                reply = {"rev": "abcdef", "status": status, "finishedAt": "new"}
                if status in ("deployed", "mismatch"):
                    reply.update(
                        status="deployed",
                        installed=expected if status == "deployed" else {},
                    )
                tmp = stage / "reply.tmp"
                tmp.write_text(json.dumps(reply))
                tmp.replace(result)
                _, error = proc.communicate(timeout=5)
                self.assertEqual(
                    proc.returncode, 0 if status == "deployed" else 1, error
                )
                if status in ("refused", "rolled-back"):
                    self.assertIn(status.encode(), error)
            finally:
                if proc.poll() is None:
                    proc.kill()

    def test_timeout_does_not_consume_stale_success(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage = Path(tmp)
            for name in [
                "bin/browser",
                "bin/browser-security-key",
                "browser-tls/libgiognutls.so",
            ]:
                (stage / name).parent.mkdir(parents=True, exist_ok=True)
                (stage / name).touch()
            (stage / "result.json").write_text('{"rev":"old","status":"deployed"}')
            with self.assertRaisesRegex(SystemExit, "No fresh broker result"):
                deploy(stage, "old", timeout=0.1)
            self.assertTrue((stage / "request.json").exists())


class HalcyonDeployTest(unittest.TestCase):
    EXECUTABLES = {
        "bin/browser",
        "bin/browser-security-key",
        "halcyon/libexec/wpe-webkit-2.0/WPEWebProcess",
        "halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess",
        "halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess",
    }

    def test_managed_deployment(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, stage, env = self.fixture(tmp)
            expected = {
                name: hashlib.sha256(name.encode()).hexdigest()
                for name in HALCYON_ARTIFACTS
            }
            result = stage / "result.json"
            result.write_text(
                json.dumps(
                    {"status": "deployed", "rev": "abcdef", "installed": expected}
                )
            )
            with subprocess.Popen(
                [root / "deploy.sh", "--halcyon"], env=env, stderr=subprocess.PIPE
            ) as proc:
                try:
                    request = stage / "request.json"
                    deadline = time.monotonic() + 10
                    while (
                        not request.exists()
                        and time.monotonic() < deadline
                        and proc.poll() is None
                    ):
                        time.sleep(0.02)
                    self.assertEqual(
                        json.loads(request.read_text()),
                        {"rev": "abcdef", "sha256": expected},
                    )
                    request.unlink()
                    for name in HALCYON_ARTIFACTS:
                        staged = stage / name
                        self.assertFalse(staged.is_symlink(), name)
                        self.assertEqual(staged.read_bytes(), name.encode(), name)
                        mode = stat.S_IMODE(staged.stat().st_mode)
                        self.assertEqual(
                            mode, 0o755 if name in self.EXECUTABLES else 0o644, name
                        )
                    reply = stage / "reply.tmp"
                    reply.write_text(
                        json.dumps(
                            {
                                "rev": "abcdef",
                                "status": "deployed",
                                "installed": expected,
                            }
                        )
                    )
                    reply.replace(result)
                    _, error = proc.communicate(timeout=10)
                    self.assertEqual(proc.returncode, 0, error)
                finally:
                    if proc.poll() is None:
                        proc.kill()
            self.assertFalse((root / ".local").exists())
            self.assertFalse((root / ".config").exists())

    def test_missing_halcyon_file_publishes_no_request(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, stage, env = self.fixture(tmp)
            missing = (
                root
                / "target/halcyon-engine/image"
                / tmp.lstrip("/")
                / ".local/libexec/browser/halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess"
            )
            missing.unlink()
            result = subprocess.run(
                [root / "deploy.sh", "--halcyon"], env=env, capture_output=True
            )
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertFalse((stage / "request.json").exists())

    def test_standalone_halcyon_uses_transient_unit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root, stage, env = self.fixture(tmp)
            shutil.rmtree(stage)
            result = subprocess.run(
                [root / "deploy.sh", "--halcyon"], env=env, check=False
            )
            self.assertEqual(result.returncode, 0)
            self.assertEqual((root / "called").read_text(), "systemd-run\n")
            self.assertFalse((root / ".deploy-aso").exists())
            self.assertTrue(
                (root / ".local/share/applications/browser.desktop").exists()
            )

    def fixture(self, tmp):
        repo = Path(__file__).resolve().parents[1]
        root = Path(tmp)
        shutil.copy(repo / "deploy.sh", root)
        (root / "scripts").mkdir()
        shutil.copy(repo / "scripts/request_agent_deploy.py", root / "scripts")
        (root / "scripts/build_browser_tls.py").touch()
        (root / "assets").mkdir()
        shutil.copy(repo / "assets/browser.desktop", root / "assets/browser.desktop")
        (root / "assets/browser.svg").touch()
        for name in ("libWPEWebKit-2.0.so.1", "libwpe_webgpu_native.so"):
            (root / f"target/halcyon-engine/prefix/lib/{name}").parent.mkdir(
                parents=True, exist_ok=True
            )
            (root / f"target/halcyon-engine/prefix/lib/{name}").write_bytes(
                name.encode()
            )
        stage = root / ".deploy-aso"
        stage.mkdir()
        engine = (
            root
            / "target/halcyon-engine/image"
            / tmp.lstrip("/")
            / ".local/libexec/browser/halcyon"
        )
        contents = {
            "halcyon/lib/libwpe_webgpu_native.so": b"halcyon/lib/libwpe_webgpu_native.so",
            "halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so": b"halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so",
            "halcyon/libexec/wpe-webkit-2.0/WPEWebProcess": b"halcyon/libexec/wpe-webkit-2.0/WPEWebProcess",
            "halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess": b"halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess",
            "halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess": b"halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess",
            "halcyon/share/wpe-webkit-2.0/inspector.gresource": b"halcyon/share/wpe-webkit-2.0/inspector.gresource",
        }
        for rel, data in contents.items():
            path = engine / rel.removeprefix("halcyon/")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        real = engine / "lib/libWPEWebKit-2.0.so.1.2.3"
        real.parent.mkdir(parents=True, exist_ok=True)
        real.write_bytes(b"halcyon/lib/libWPEWebKit-2.0.so.1")
        (engine / "lib/libWPEWebKit-2.0.so.1").symlink_to("libWPEWebKit-2.0.so.1.2.3")
        for rel in ("bin/browser", "bin/browser-security-key"):
            path = root / "target/release" / rel.removeprefix("bin/")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(rel.encode())
        tls = root / "target/browser-tls/libgiognutls.so"
        tls.parent.mkdir(parents=True, exist_ok=True)
        tls.write_bytes(b"browser-tls/libgiognutls.so")
        env = dict(
            os.environ,
            HOME=tmp,
            XDG_CONFIG_HOME=f"{tmp}/.config",
            PATH=f"{tmp}:{os.environ['PATH']}",
        )
        for tool, command in [
            ("cargo", "exit 0"),
            ("git", "echo abcdef"),
            ("touch", 'exec /usr/bin/touch "$@"'),
            ("install", 'exec /usr/bin/install "$@"'),
            ("awk", 'exec /usr/bin/awk "$@"'),
            ("systemctl", 'exec /usr/bin/true "$@"'),
            ("systemd-run", 'printf "systemd-run\\n" >>"$CALLED"'),
        ]:
            stub = root / tool
            stub.write_text(f"#!/bin/sh\n{command}\n")
            stub.chmod(0o755)
        env["CALLED"] = str(root / "called")
        return root, stage, env

    def test_artifact_sets_and_timeouts(self):
        self.assertEqual(ARTIFACT_SETS["aso"], HALCYON_ARTIFACTS)
        self.assertEqual(len(HALCYON_ARTIFACTS), 10)
        self.assertEqual(TIMEOUTS["aso"], 300)
        self.assertEqual(TIMEOUTS["agent"], 120)


if __name__ == "__main__":
    unittest.main()
