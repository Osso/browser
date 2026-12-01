"""A failed release build must not replace the running browser."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class DeployTest(unittest.TestCase):
    def test_build_failure_preserves_running_service(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            script = root / 'deploy.sh'
            shutil.copy(Path(__file__).resolve().parents[1] / 'deploy.sh', script)
            for name in ('cargo', 'install', 'systemctl', 'systemd-run'):
                executable = root / name
                executable.write_text('#!/bin/sh\n' + (
                    'exit 42\n' if name == 'cargo' else 'touch "$MUTATED"\n'
                ))
                executable.chmod(0o755)
            marker = root / 'changed'
            env = dict(os.environ, PATH=f'{root}:{os.environ["PATH"]}', MUTATED=str(marker))
            result = subprocess.run([script], env=env, check=False)
            self.assertEqual(result.returncode, 42)
            self.assertFalse(marker.exists())


if __name__ == '__main__':
    unittest.main()
