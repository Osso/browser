import hashlib
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from ca_ui_check import certificate_fingerprint, create_ca


class CertificateFingerprintTest(unittest.TestCase):
    def test_fixture_is_a_ca_without_system_openssl_extensions(self):
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.dict(os.environ, {"OPENSSL_CONF": os.devnull}),
        ):
            pem, _ = create_ca(Path(tmp))
            constraints = subprocess.run(
                ["openssl", "x509", "-in", pem, "-noout", "-ext", "basicConstraints"],
                check=True,
                capture_output=True,
                text=True,
                timeout=10,
            ).stdout
            self.assertIn("CA:TRUE", constraints)

    def test_fingerprints_match_der_without_replacing_other_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            evidence = [
                directory / name
                for name in ("synthetic-ca.der", "imported-ca.der", "synthetic-ca.key")
            ]
            for file in evidence:
                file.write_bytes(b"existing evidence")
            pem, generated = create_ca(directory)
            imported = directory / "installed.pem"
            imported.write_bytes(pem.read_bytes())
            expected = hashlib.sha256(
                ssl.PEM_cert_to_DER_cert(pem.read_text())
            ).hexdigest()
            self.assertEqual(generated, expected)
            self.assertEqual(certificate_fingerprint(imported), expected)
            for file in evidence:
                self.assertEqual(file.read_bytes(), b"existing evidence")
