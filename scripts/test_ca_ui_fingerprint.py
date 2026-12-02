import hashlib
from pathlib import Path
import ssl
import tempfile
import unittest

from ca_ui_check import certificate_fingerprint, create_ca


class CertificateFingerprintTest(unittest.TestCase):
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
