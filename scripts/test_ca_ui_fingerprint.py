import hashlib
import os
import ssl
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from ca_trust_check import imported_anchor
from ca_ui_check import PREVIEW_CA, certificate_fingerprint
from site_connection_check import make_certificate


class CertificateFingerprintTest(unittest.TestCase):
    def test_preview_certificate_is_the_private_seat_ca(self):
        fields = subprocess.run(
            [
                "openssl",
                "x509",
                "-in",
                PREVIEW_CA,
                "-noout",
                "-subject",
                "-nameopt",
                "RFC2253",
                "-ext",
                "basicConstraints",
            ],
            check=True,
            capture_output=True,
            text=True,
            timeout=10,
        ).stdout
        lines = {line.strip() for line in fields.splitlines()}
        self.assertIn("subject=CN=Private Seat CA", lines)
        self.assertIn("X509v3 Basic Constraints: critical", lines)
        self.assertIn("CA:TRUE", lines)

    def test_site_certificates_verify_only_for_their_issuer_and_names(self):
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.dict(os.environ, {"OPENSSL_CONF": os.devnull}),
        ):
            directory = Path(tmp)
            make_certificate(directory)
            roots = ("anchors/root.pem", "untrusted-root.pem")
            for leaf, issuer, hostname, loopback_ip in (
                ("valid", roots[0], "localhost", False),
                ("wrong-host", roots[0], "wrong.localhost", False),
                ("trust-first", roots[1], "localhost", True),
                ("trust-replacement", roots[1], "localhost", True),
            ):
                checks = (
                    (
                        next(root for root in roots if root != issuer),
                        "-verify_hostname",
                        hostname,
                        False,
                    ),
                    (issuer, "-verify_hostname", "localhost", hostname == "localhost"),
                    (
                        issuer,
                        "-verify_hostname",
                        "wrong.localhost",
                        hostname == "wrong.localhost",
                    ),
                    (issuer, "-verify_ip", "127.0.0.1", loopback_ip),
                )
                for root, option, address, expected in checks:
                    with self.subTest(leaf=leaf, root=root, address=address):
                        result = subprocess.run(
                            [
                                "openssl",
                                "verify",
                                "-trusted",
                                root,
                                "-purpose",
                                "sslserver",
                                option,
                                address,
                                f"{leaf}.pem",
                            ],
                            cwd=directory,
                            check=False,
                            capture_output=True,
                            text=True,
                            timeout=10,
                        )
                        self.assertEqual(
                            result.returncode == 0, expected, result.stderr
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
            imported = directory / "synthetic-ca.pem"
            imported.write_bytes(PREVIEW_CA.read_bytes())
            expected = hashlib.sha256(
                ssl.PEM_cert_to_DER_cert(imported.read_text())
            ).hexdigest()
            self.assertEqual(certificate_fingerprint(imported), expected)
            anchor = imported_anchor(imported, directory)
            self.assertEqual(anchor.name, f"{expected}.pem")
            self.assertEqual(anchor.read_bytes(), PREVIEW_CA.read_bytes())
            for file in evidence:
                self.assertEqual(file.read_bytes(), b"existing evidence")
