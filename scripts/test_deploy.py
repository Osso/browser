"""Failed release and TLS module builds must not replace the running browser."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class DeployTest(unittest.TestCase):
    def test_build_failure_preserves_running_service(self):
        self.assert_build_failure('cargo', 42)

    def test_tls_build_failure_preserves_running_service(self):
        self.assert_build_failure('python3', 43)

    def assert_build_failure(self, failing_command, exit_code):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            script = root / 'deploy.sh'
            shutil.copy(Path(__file__).resolve().parents[1] / 'deploy.sh', script)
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


if __name__ == '__main__':
    unittest.main()
