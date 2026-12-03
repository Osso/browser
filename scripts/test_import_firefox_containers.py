import json
import os
import resource
import sqlite3
import subprocess
import sys
import tempfile
import tomllib
import tracemalloc
import unittest
from unittest.mock import patch
from pathlib import Path

from import_firefox_containers import decompress_snappy, find_database

SCRIPT = Path(__file__).with_name("import_firefox_containers.py")
UUID = "c8531cc4-7b8f-4a85-b7bf-19ce725d0245"
DATABASE = "3647222921wleabcEoxlt-eengsairo.sqlite"

# Captured assignment, with the hostname, ID, UUID and flag replaced before
# re-compressing. It contains userContextId as the string "8".
REDACTED_ASSIGNMENT = bytes.fromhex(
    "d801040300010104f1ff0106700800ffff0d0000800400ffff75736572436f6e746578"
    "744964000000010d18003801290c000000080d10406e6576657241736b010000000200"
    "ffff140d18686964656e746974794d61634164646f6e55554944000000002400000560"
    "00300d01002d01083a0500110104000019681c686f73746e616d6511607c7777772e"
    "72656461637465642e6578616d706c6500000000000000001300ffff"
)


def integer_assignment(context_id):
    # 56-byte raw Snappy literal: structured-clone header, object with one
    # Latin-1 property name and an int32 value, then the end-of-object tag.
    return (
        bytes.fromhex("38dc 030000000000f1ff 000000000800ffff 0d0000800400ffff")
        + b"userContextId\0\0\0"
        + context_id.to_bytes(4, "little")
        + bytes.fromhex("0300ffff 000000001300ffff")
    )


def idb_ascii(text):
    return bytes(ord(char) + 1 for char in text)


def site_key(host):
    return b"\x30" + idb_ascii("siteContainerMap@@_" + host)


def add_record(db, key, value):
    db.execute("INSERT INTO object_data VALUES (1, ?, NULL, ?)", (key, value))


class SnappyCopyTest(unittest.TestCase):
    def test_copy_tags_read_the_requested_span_including_overlaps(self):
        # Each block begins with the literal abcde. The first byte is the decoded size.
        for copy, suffix in (
            ("06 05 00", b"ab"),  # two bytes, distance five
            ("12 05 00", b"abcde"),  # five bytes, distance five
            ("09 03", b"cdecde"),  # six bytes, distance three
            ("1f 03 00 00 00", b"cdecdecd"),  # eight bytes, distance three
            ("fe 01 00", b"e" * 64),  # maximum copy length, distance one
        ):
            with self.subTest(copy=copy):
                block = bytes([5 + len(suffix), 0x10]) + b"abcde" + bytes.fromhex(copy)
                self.assertEqual(decompress_snappy(block), b"abcde" + suffix)


class ImportFirefoxContainersTest(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.profile = root / "firefox"
        self.config = root / "xdg"
        self.database = (
            self.profile
            / "storage/default"
            / f"moz-extension+++{UUID}^userContextId=4294967295"
            / "idb"
            / DATABASE
        )
        self.database.parent.mkdir(parents=True)
        prefs = json.dumps(json.dumps({"@testpilot-containers": UUID}))
        (self.profile / "prefs.js").write_text(
            f'user_pref("extensions.webextensions.uuids", {prefs});\n', encoding="utf-8"
        )
        identities = [
            {
                "userContextId": 8,
                "name": "Góogle",
                "public": True,
                "color": "orange",
                "icon": "fingerprint",
            },
            {
                "userContextId": 15,
                "name": "Google",
                "public": True,
                "color": "purple",
                "icon": "circle",
            },
            {
                "userContextId": 20,
                "l10nId": "user-context-personal",
                "public": True,
                "color": "gray",
                "icon": "briefcase",
            },
            {
                "userContextId": 100,
                "name": "Not marked public",
            },
            {
                "userContextId": 99,
                "name": "Private",
                "public": False,
                "color": "toolbar",
                "icon": "circle",
            },
        ]
        (self.profile / "containers.json").write_text(
            json.dumps({"identities": identities}), encoding="utf-8"
        )
        self.db = sqlite3.connect(self.database)
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE object_store (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
            INSERT INTO object_store VALUES (1, 'storage-local-data');
            CREATE TABLE object_data (
                object_store_id INTEGER NOT NULL, key BLOB NOT NULL, file_ids TEXT, data BLOB NOT NULL,
                PRIMARY KEY (object_store_id, key)
            ) WITHOUT ROWID;
            PRAGMA journal_mode = WAL;
            PRAGMA wal_autocheckpoint = 0;
        """)

    def run_import(self, *args, file_limit=None):
        def limit_file_size():
            resource.setrlimit(resource.RLIMIT_FSIZE, (file_limit, file_limit))

        return subprocess.run(
            [sys.executable, SCRIPT, "--profile", self.profile, *args],
            env={**os.environ, "XDG_CONFIG_HOME": str(self.config)},
            preexec_fn=limit_file_size if file_limit is not None else None,
            capture_output=True,
            check=False,
            text=True,
            timeout=10,
        )

    def test_generated_ids_skip_names_that_already_use_a_numbered_suffix(self):
        names = ["Work-2", "Work", "Wörk", "Work-2", "日本語", "中文"]
        identities = [
            {
                "userContextId": i,
                "public": True,
                "name": name,
                "color": "blue",
                "icon": "circle",
            }
            for i, name in enumerate(names, 1)
        ]
        (self.profile / "containers.json").write_text(
            json.dumps({"identities": identities})
        )
        result = self.run_import()
        self.assertEqual(result.returncode, 0, result.stderr)
        entries = tomllib.loads((self.config / "browser/containers.toml").read_text())[
            "container"
        ]
        self.assertEqual(
            [row["id"] for row in entries],
            ["work-2", "work", "work-3", "work-2-2", "container", "container-2"],
        )
        self.assertEqual([row["name"] for row in entries], names)

    def test_imports_assignments_from_wal_and_reports_only_assignment_errors(self):
        add_record(self.db, site_key("www.redacted.example"), REDACTED_ASSIGNMENT)
        add_record(self.db, site_key("split.example"), integer_assignment(8))
        add_record(self.db, site_key("www.split.example"), integer_assignment(15))
        prefix = b"\x30" + idb_ascii("siteContainerMap@@_")
        idn_key = prefix + b"c\x80\x7ddifs/\xe2\xa7\x80/fybnqmf"
        add_record(self.db, idn_key, integer_assignment(15))
        add_record(self.db, site_key("private.example"), integer_assignment(99))
        add_record(self.db, site_key("broken.example"), b"\x80")
        add_record(self.db, b"\x30" + idb_ascii("identitiesState@@_unrelated"), b"bad")
        self.db.commit()

        result = self.run_import()
        self.assertEqual(result.returncode, 0, result.stderr)
        output = self.config / "browser/containers.toml"
        entries = tomllib.loads(output.read_text(encoding="utf-8"))["container"]
        self.assertEqual(
            entries,
            [
                {
                    "id": "google",
                    "name": "Góogle",
                    "color": "orange",
                    "icon": "fingerprint",
                    "sites": ["redacted.example", "split.example"],
                },
                {
                    "id": "google-2",
                    "name": "Google",
                    "color": "purple",
                    "icon": "circle",
                    "sites": ["bücher.語.example", "www.split.example"],
                },
                {
                    "id": "user-context-personal",
                    "name": "user-context-personal",
                    "color": "toolbar",
                    "icon": "briefcase",
                    "sites": [],
                },
            ],
        )
        for entry in entries:
            self.assertEqual(list(entry), ["id", "name", "color", "icon", "sites"])
        self.assertIn(
            "Dropped assignments to non-public or missing containers: 1", result.stdout
        )
        self.assertIn("Undecodable assignment records: 1", result.stdout)
        self.assertEqual(result.stderr, "  1: truncated binary data\n")

    def test_assignment_prefixes_exclude_neighboring_keys_and_other_stores(self):
        for name in ("siteContainerMap@@", "wildcardMap@@"):
            for suffix in ("^", "`", "`other.example"):
                add_record(self.db, b"\x30" + idb_ascii(name + suffix), b"unrelated")
        add_record(self.db, site_key(""), integer_assignment(8))
        add_record(self.db, site_key("docs.example"), integer_assignment(8))
        wildcard = b"\x30" + idb_ascii("wildcardMap@@_*.example")
        add_record(self.db, wildcard, b"wildcard")
        self.db.execute("INSERT INTO object_store VALUES (2, 'other')")
        self.db.executemany(
            "INSERT INTO object_data VALUES (2, ?, NULL, ?)",
            [
                (wildcard, b"other wildcard"),
                (site_key("skip.example"), integer_assignment(8)),
            ],
        )
        self.db.commit()

        result = self.run_import()
        self.assertEqual(result.returncode, 0, result.stderr)
        entries = tomllib.loads((self.config / "browser/containers.toml").read_text())[
            "container"
        ]
        self.assertEqual([e["sites"] for e in entries], [["docs.example"], [], []])
        self.assertIn("Undecodable assignment records: 2", result.stdout)
        self.assertEqual(
            result.stderr.splitlines(),
            [
                "  1: site record has no hostname in its key",
                "  1: unsupported wildcard assignment record",
            ],
        )

    def test_missing_assignment_store_is_not_an_empty_import(self):
        output = self.config.parent / "containers.toml"
        add_record(self.db, site_key("docs.example"), integer_assignment(8))
        self.db.commit()
        result = self.run_import("--out", output)
        self.assertEqual(result.returncode, 0, result.stderr)
        original = output.read_bytes()
        self.assertIn(b'"docs.example"', original)

        self.db.execute("UPDATE object_store SET name = 'unrelated-store'")
        self.db.commit()
        result = self.run_import("--out", output)
        self.assertEqual(result.returncode, 1)
        self.assertIn("no storage-local-data store", result.stderr)
        self.assertEqual(output.read_bytes(), original)

    def test_preference_lookup_uses_the_first_match_without_buffering_the_file(self):
        prefs = self.profile / "prefs.js"
        first = prefs.read_bytes()
        with prefs.open("wb") as file:
            for _ in range(20_000):
                file.write(b'user_pref("fixture.unrelated", "value");\r\n')
            file.write(first)
            file.write(b'user_pref("extensions.webextensions.uuids", null);')
        tracemalloc.start()
        try:
            database = find_database(self.profile, prefs)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        self.assertEqual(database, self.database)
        self.assertLess(peak, 256 * 1024)

    def test_invalid_utf8_after_uuid_preserves_existing_config(self):
        prefs = self.profile / "prefs.js"
        with prefs.open("ab") as file:
            file.write(b"// padding\n" * 2000 + b"\xff")
        output = self.config.parent / "existing.toml"
        output.write_bytes(b"# existing configuration\n")
        result = self.run_import("--out", output)
        self.assertEqual(result.returncode, 1)
        self.assertIn("utf-8", result.stderr)
        self.assertEqual(output.read_bytes(), b"# existing configuration\n")

    def test_malformed_extension_uuid_preference_preserves_existing_config(self):
        output = self.config.parent / "existing.toml"
        output.write_bytes(b"# existing configuration\n")
        for value, message in [
            (None, "extensions.webextensions.uuids must be a string"),
            (
                json.dumps(None),
                "extensions.webextensions.uuids must contain a JSON object",
            ),
            (
                json.dumps({"@testpilot-containers": 27}),
                "Multi-Account Containers UUID must be a string",
            ),
        ]:
            with self.subTest(value=value):
                (self.profile / "prefs.js").write_text(
                    f'user_pref("extensions.webextensions.uuids", {json.dumps(value)});\n'
                )
                result = self.run_import("--out", output)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(
                    result.stderr.strip(), f"Import failed: prefs.js: {message}"
                )
                self.assertEqual(output.read_bytes(), b"# existing configuration\n")

    def test_invalid_identity_list_preserves_existing_config(self):
        containers = self.profile / "containers.json"
        output = self.config.parent / "existing.toml"
        original = b'[[container]]\nid = "work"\n'
        output.write_bytes(original)
        for document, diagnostic in [
            ([], "identities must be an array"),
            ({"identities": {}}, "identities must be an array"),
            ({"identities": [None]}, "identities[0] must be an object"),
            (
                {"identities": [{"public": "true"}]},
                "identities[0].public must be a boolean",
            ),
            ({"identities": [{"public": 1}]}, "identities[0].public must be a boolean"),
            (
                {"identities": [{"public": None}]},
                "identities[0].public must be a boolean",
            ),
            (
                {"identities": [{"public": True, "userContextId": True}]},
                "identities[0].userContextId must be an integer",
            ),
        ]:
            with self.subTest(document=document):
                containers.write_text(json.dumps(document), encoding="utf-8")
                result = self.run_import("--out", output)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(
                    f"Import failed: containers.json: {diagnostic}", result.stderr
                )
                self.assertEqual(output.read_bytes(), original)

    def test_invalid_display_fields_preserve_existing_config(self):
        containers = self.profile / "containers.json"
        data = json.loads(containers.read_bytes())
        output = self.config.parent / "containers.toml"
        original = b'[[container]]\nid = "work"\nname = "Work"\ncolor = "blue"\nicon = "circle"\n'
        output.write_bytes(original)
        original_identity = data["identities"][0]
        for key, value, diagnostic in [
            ("name", " \t ", "needs a nonblank name"),
            ("name", 42, "needs a nonblank name"),
            ("name", None, "needs a nonblank name"),
            ("color", "magenta", "has unsupported color 'magenta'"),
            ("color", [], "has unsupported color []"),
            ("icon", 3, "needs a string icon"),
        ]:
            with self.subTest(key=key, value=value):
                data["identities"][0] = {**original_identity, key: value}
                containers.write_text(json.dumps(data), encoding="utf-8")
                result = self.run_import("--out", output)
                self.assertEqual(result.returncode, 1)
                self.assertIn(f"public container 8 {diagnostic}", result.stderr)
                self.assertEqual(output.read_bytes(), original)

    def test_duplicate_public_ids_do_not_reassign_sites_or_replace_output(self):
        containers = self.profile / "containers.json"
        data = json.loads(containers.read_bytes())
        data["identities"][1]["userContextId"] = 8
        containers.write_text(json.dumps(data), encoding="utf-8")
        add_record(self.db, site_key("sample.test"), integer_assignment(8))
        self.db.commit()
        output = self.config.parent / "containers.toml"
        original = b'[[container]]\nid = "work"\nsites = ["sample.test"]\n'
        output.write_bytes(original)

        result = self.run_import("--out", output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("duplicate public userContextId 8", result.stderr)
        self.assertEqual(output.read_bytes(), original)

    def test_valid_empty_identity_list_imports_no_containers(self):
        (self.profile / "containers.json").write_text(
            '{"identities": []}', encoding="utf-8"
        )
        output = self.config.parent / "empty.toml"
        result = self.run_import("--out", output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(output.read_bytes(), b"")
        self.assertIn("Total: 0 containers, 0 sites", result.stdout)

    def test_ascii_output_does_not_turn_a_successful_import_into_a_failure(self):
        with patch.dict(os.environ, {"PYTHONIOENCODING": "ascii:strict"}):
            result = self.run_import()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(r"G\xf3ogle: 0", result.stdout)
        self.assertIn("Total: 3 containers, 0 sites", result.stdout)
        output = self.config / "browser/containers.toml"
        self.assertEqual(
            tomllib.loads(output.read_text(encoding="utf-8"))["container"][0]["name"],
            "Góogle",
        )

    def test_unencodable_name_preserves_existing_config(self):
        containers = self.profile / "containers.json"
        identities = json.loads(containers.read_text(encoding="utf-8"))
        identities["identities"][0]["name"] = "Work\ud800"
        containers.write_text(json.dumps(identities), encoding="utf-8")
        output = self.config / "browser/containers.toml"
        output.parent.mkdir(parents=True)
        original = b'[[container]]\nid = "work"\n'
        output.write_bytes(original)

        result = self.run_import()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Import failed:", result.stderr)
        self.assertEqual(output.read_bytes(), original)

    def test_write_failure_keeps_the_complete_previous_config(self):
        containers = self.profile / "containers.json"
        data = json.loads(containers.read_bytes())
        # This name appears twice in the output (display name and generated ID).
        data["identities"][0]["name"] = "a" * 40000
        containers.write_text(json.dumps(data), encoding="utf-8")
        self.config.mkdir()
        output = self.config / "containers.toml"
        original = b'[[container]]\nid = "original"\n'
        output.write_bytes(original)

        result = self.run_import("--out", output, file_limit=65536)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("File too large", result.stderr)
        self.assertEqual(output.read_bytes(), original)
        self.assertEqual(list(self.config.iterdir()), [output])

    def test_replaces_symlink_target_and_preserves_mode(self):
        self.config.mkdir()
        target = self.config / "actual.toml"
        target.write_bytes(b"# previous config")
        target.chmod(0o640)
        link = self.config / "linked.toml"
        link.symlink_to(target.name)
        result = self.run_import("--out", link)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(link.readlink(), Path(target.name))
        self.assertEqual(
            tomllib.loads(target.read_text())["container"][0]["id"], "google"
        )
        self.assertEqual(target.stat().st_mode & 0o777, 0o640)

    def test_explicit_output_leaves_default_unused_and_refuses_profile_output(self):
        output = self.config.parent / "custom.toml"
        result = self.run_import("--out", output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(output.is_file())
        self.assertFalse(self.config.exists())

        profile_output = self.profile / "containers.toml"
        result = self.run_import("--out", profile_output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "the output cannot be inside the read-only Firefox profile", result.stderr
        )
        self.assertFalse(profile_output.exists())


if __name__ == "__main__":
    unittest.main()
