"""Failed, refused, rolled-back and managed staging deploys must not replace
the running browser or touch local install state."""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import time
import unittest

REPO = Path(__file__).resolve().parents[1]
REV = 'a' * 40
ARTIFACTS = {
    'bin/browser': b'fake browser binary\n',
    'bin/browser-security-key': b'fake security key helper\n',
    'browser-tls/libgiognutls.so': b'fake TLS module\n',
}


class DeployTest(unittest.TestCase):
    def test_build_failure_preserves_running_service(self):
        self.assert_build_failure('cargo', 42)

    def test_tls_build_failure_preserves_running_service(self):
        self.assert_build_failure('python3', 43)

    def test_managed_agent_stages_and_waits_for_deployed_result(self):
        self.assert_managed_agent('deployed', 0)

    def test_managed_agent_refused_result_fails_without_local_install(self):
        self.assert_managed_agent('refused', 1)

    def test_managed_agent_rolled_back_result_fails(self):
        self.assert_managed_agent('rolled-back', 1)

    def test_managed_agent_ignores_stale_result_for_same_rev(self):
        # A result.json left over from an earlier request for this rev must
        # not satisfy a later request; only a fresh write counts.
        with managed_fixture(self, status='deployed', stale=True) as fixture:
            result = fixture.run_deploy()
            fixture.assert_staged_request()
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(fixture.broker.observed_status, 'deployed')

    def test_managed_agent_timeout_leaves_request_published(self):
        with managed_fixture(self, status=None) as fixture:
            result = fixture.run_deploy(env={'DEPLOY_AGENT_TIMEOUT': '1'})
            fixture.assert_staged_request()
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)

    def assert_build_failure(self, failing_command, exit_code):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            script = root / 'deploy.sh'
            shutil.copy(REPO / 'deploy.sh', script)
            for name in ('cargo', 'python3', 'install', 'systemctl', 'systemd-run'):
                executable = root / name
                if name == failing_command:
                    body = f'exit {exit_code}\n'
                elif name in ('cargo', 'python3'):
                    body = 'exit 0\n'
                else:
                    body = 'touch "$MUTATED"\n'
                executable.write_text('#!/bin/sh\n' + body)
                executable.chmod(0o755)
            marker = root / 'changed'
            env = dict(os.environ, PATH=f'{root}:{os.environ["PATH"]}', MUTATED=str(marker))
            result = subprocess.run([script], env=env, check=False)
            self.assertEqual(result.returncode, exit_code)
            self.assertFalse(marker.exists())

    def assert_managed_agent(self, status, exit_code):
        with managed_fixture(self, status=status) as fixture:
            result = fixture.run_deploy()
            fixture.assert_staged_request()
            self.assertEqual(result.returncode, exit_code, result.stdout + result.stderr)
            self.assertEqual(fixture.broker.observed_status, status)


class FakeBroker(threading.Thread):
    """Watch request.json like the host broker and write result.json."""

    def __init__(self, staging, status, delay=0.2):
        super().__init__(daemon=True)
        self.staging = staging
        self.status = status
        self.delay = delay
        self.request = None
        self.observed_status = None

    def run(self):
        request_path = self.staging / 'request.json'
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            try:
                self.request = json.loads(request_path.read_text())
                break
            except (OSError, json.JSONDecodeError):
                time.sleep(0.05)
        if self.request is None or self.status is None:
            return
        # Artifacts must already be staged when the request appears.
        for name in ARTIFACTS:
            if not (self.staging / name).is_file():
                return
        time.sleep(self.delay)
        installed = {
            name: hashlib.sha256((self.staging / name).read_bytes()).hexdigest()
            for name in ARTIFACTS
        }
        # A fresh broker write has fresh timestamps, so its bytes differ
        # from any stale result.json left by an earlier request.
        now = datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')
        result = {
            'startedAt': now,
            'rev': self.request['rev'],
            'status': self.status,
            'installed': installed,
            'finishedAt': now,
        }
        self.observed_status = self.status
        (self.staging / 'result.json').write_text(json.dumps(result, indent=2) + '\n')


class ManagedFixture:
    def __init__(self, case, status=None, stale=False):
        self.case = case
        self.status = status
        self.stale = stale
        self.temp = None
        self.home = None
        self.staging = None
        self.broker = None

    def __enter__(self):
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.home = root / 'home'
        # The checkout lives under the fake HOME so target/agent artifacts
        # stay inside the fixture; deploy.sh cds to its own directory.
        self.checkout = self.home / 'src'
        self.checkout.mkdir(parents=True)
        shutil.copy(REPO / 'deploy.sh', self.checkout / 'deploy.sh')
        self.staging = self.home / '.deploy-agent'
        self.staging.mkdir()
        self.broker_bin = root / 'bin'
        self.broker_bin.mkdir()
        self.write_stubs(root)
        self.write_artifacts()
        if self.stale:
            self.write_stale_result(root)
        else:
            self.broker = FakeBroker(self.staging, self.status)
            self.broker.start()
        return self

    def __exit__(self, *exc):
        self.temp.cleanup()
        return False

    def write_stubs(self, root):
        real_python3 = shutil.which('python3')
        # The build outputs already exist in the fixture checkout; the
        # cargo stub just succeeds like a completed build.
        (self.broker_bin / 'cargo').write_text('#!/bin/sh\nexit 0\n')
        # The TLS build script is a no-op here; the module is pre-staged.
        (self.broker_bin / 'python3').write_text(
            '#!/bin/sh\n'
            'case "$1" in\n'
            '  *build_browser_tls.py) exit 0 ;;\n'
            f'  *) exec {real_python3} "$@" ;;\n'
            'esac\n'
        )
        (self.broker_bin / 'git').write_text(f'#!/bin/sh\necho {REV}\n')
        for name in ('systemctl', 'systemd-run', 'envsubst'):
            stub = self.broker_bin / name
            stub.write_text(f'#!/bin/sh\ntouch "{root}/mutated-{name}"\n')
        for stub in self.broker_bin.iterdir():
            stub.chmod(0o755)

    def write_artifacts(self):
        for rel, data in ARTIFACTS.items():
            if rel == 'browser-tls/libgiognutls.so':
                path = self.checkout / 'target' / 'agent' / rel
            else:
                path = self.checkout / 'target' / 'agent' / 'release' / Path(rel).name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def write_stale_result(self, root):
        # Pre-existing result for this rev, plus a broker that overwrites it
        # only after the new request lands.
        installed = {
            name: hashlib.sha256(data).hexdigest() for name, data in ARTIFACTS.items()
        }
        stale = {
            'startedAt': '2026-12-14T00:00:00Z',
            'rev': REV,
            'status': 'deployed',
            'installed': installed,
            'finishedAt': '2026-12-14T00:00:01Z',
        }
        (self.staging / 'result.json').write_text(json.dumps(stale, indent=2) + '\n')
        self.broker = FakeBroker(self.staging, self.status, delay=0.6)
        self.broker.start()

    def run_deploy(self, env=None):
        full_env = dict(
            os.environ,
            HOME=str(self.home),
            PATH=f'{self.broker_bin}:{os.environ["PATH"]}',
        )
        full_env.pop('XDG_CONFIG_HOME', None)
        full_env.pop('XDG_DATA_HOME', None)
        if env:
            full_env.update(env)
        return subprocess.run(
            ['sh', 'deploy.sh', '--agent'],
            cwd=self.checkout,
            env=full_env,
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )

    def assert_staged_request(self):
        self.case.assertEqual(self.broker.request['rev'], REV)
        self.case.assertEqual(set(self.broker.request['sha256']), set(ARTIFACTS))
        for name, data in ARTIFACTS.items():
            staged = self.staging / name
            self.case.assertTrue(staged.is_file(), name)
            self.case.assertEqual(staged.read_bytes(), data)
            self.case.assertEqual(
                self.broker.request['sha256'][name],
                hashlib.sha256(data).hexdigest(),
            )
        # No local install state on the managed path.
        self.case.assertFalse((self.home / '.local').exists())
        self.case.assertFalse((self.home / '.config').exists())
        self.case.assertFalse(list(Path(self.temp.name).glob('mutated-*')))


def managed_fixture(case, status=None, stale=False):
    return ManagedFixture(case, status=status, stale=stale)


if __name__ == '__main__':
    unittest.main()
