import hashlib
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from ca_trust_check import imported_anchor
from ca_ui_check import certificate_fingerprint, create_ca
from site_connection_check import make_certificate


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

    def test_site_fixture_leaves_verify_only_with_their_own_root(self):
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.dict(os.environ, {"OPENSSL_CONF": os.devnull}),
        ):
            directory = Path(tmp)
            make_certificate(directory)
            roots = ("anchors/root.pem", "untrusted-root.pem")
            for leaf, issuer in (
                ("valid", roots[0]),
                ("wrong-host", roots[0]),
                ("trust-first", roots[1]),
                ("trust-replacement", roots[1]),
            ):
                for root in roots:
                    with self.subTest(leaf=leaf, root=root):
                        result = subprocess.run(
                            [
                                "openssl",
                                "verify",
                                "-trusted",
                                root,
                                "-purpose",
                                "sslserver",
                                f"{leaf}.pem",
                            ],
                            cwd=directory,
                            capture_output=True,
                            text=True,
                            timeout=10,
                        )
                        self.assertEqual(
                            result.returncode == 0, root == issuer, result.stderr
                        )

    def test_fingerprints_match_der_without_replacing_other_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            evidence = [
                directory / name
                for name in (
                    "synthetic-ca.der",
                    "imported-ca.der",
                    "synthetic-ca.key",
                    "authority.der",
                )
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
            anchor = imported_anchor(imported, directory)
            self.assertEqual(anchor.name, f"{expected}.pem")
            self.assertEqual(anchor.read_bytes(), pem.read_bytes())
            for file in evidence:
                self.assertEqual(file.read_bytes(), b"existing evidence")
