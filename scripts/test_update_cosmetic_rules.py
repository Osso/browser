import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from update_cosmetic_rules import extract_rules

SCRIPT = Path(__file__).with_name("update_cosmetic_rules.py")
ASSETS = SCRIPT.resolve().parents[1] / "assets" / "easylist"


class CosmeticRulesTest(unittest.TestCase):
    def test_positive_literal_domains_only(self):
        rules, disabled = extract_rules(
            "\n".join(
                [
                    "Z.example,example.org##.ad",
                    "example.org##.ad",
                    "example.org##.banner",
                    "www.example.org###sponsor",
                    "xn--bcher-kva.example##.ad",
                    "##.generic",
                    "example.org,~sub.example.org##.excluded",
                    "example.org,example.*##.wildcard",
                    "example.org,/example\\.net/##.regex",
                    "example.org,##.empty-domain",
                    "example.org,example.net:80##.port",
                    "example.org,bad-.example##.invalid-label",
                    "example.org,127.0.0.1##.ip",
                    "example.org,localhost##.single-label",
                    "example.org," + "a" * 64 + ".net##.long-label",
                    "||example.org/ads$image",
                    "! example.org##.comment",
                ]
            )
        )
        self.assertEqual(
            rules,
            {
                "example.org": [".ad", ".banner"],
                "www.example.org": ["#sponsor"],
                "xn--bcher-kva.example": [".ad"],
                "z.example": [".ad"],
            },
        )
        self.assertEqual(disabled, [])

    def test_exact_cosmetic_exceptions_are_global_and_order_independent(self):
        rules, _ = extract_rules(
            "\n".join(
                [
                    "first.example##.ad",
                    "elsewhere.example#@#.ad",
                    "second.example##.ad",
                    "~first.example#@#.excluded-exception",
                    "first.example##.excluded-exception",
                    "first.example##.generic-exception",
                    "#@#.generic-exception",
                    "first.example##.ad-banner",
                    "! first.example#@#.ad-banner",
                    "first.example##.unsupported-exception",
                    "example.*#@#.unsupported-exception",
                ]
            )
        )
        self.assertEqual(rules, {"first.example": [".ad-banner"]})

    def test_native_selectors_and_unsupported_extensions(self):
        supported = [
            "shreddit-ad-post",
            '.feed > div[data-label="Promoted"]',
            r'[data-context*="\"promoted\":true"]',
            "[data-label='a:b']",
            ".card:has(> .sponsor):not(.visible)",
            ".feed:is(.home, .popular) > :nth-child(2n + 1)",
            ".card:has(.sponsor:not(.visible))",
            "#a, #b",
            "[class^=ads i]",
        ]
        unsupported = [
            ".ad:has-text(Promoted)",
            ".ad:contains(Promoted)",
            ".ad:-abp-properties(width: 300px)",
            ".ad:has(.sponsor:contains(Promoted))",
            ".card:has(.card:has(.sponsor))",
            ".card:not(:is(:where(.ad)))",
            ".ad:style(display:block)",
            "+js(remove-node-text, script, test)",
            "script:inject(test)",
            ".ad::before",
            ".ad{color:red}",
            ".ad; color:red",
            '.ad[data-foo="</style>"]',
            '.ad[data-foo="}"]',
            '.ad[data-foo="a"] } body { color: red',
            r".ad\7b color:red",
            ".ad/*comment*/",
            '.ad[title="unclosed]',
            ".ad >",
            ".ad,",
            ".ad:has()",
            ".ad:not(> .child)",
            "." + "a" * 1024,
        ]
        text = "\n".join(
            f"reddit.com##{selector}" for selector in supported + unsupported
        )
        text += "\nreddit.com#?#.ad:contains(Ad)\nreddit.com#$#.ad { color:red }"
        self.assertEqual(extract_rules(text), ({"reddit.com": sorted(supported)}, []))

    def test_hide_exceptions_disable_host_and_descendants(self):
        rules, disabled = extract_rules(
            "\n".join(
                [
                    "example.org##.parent",
                    "ads.example.org##.child",
                    "deep.ads.example.org##.deep",
                    "notads.example.org##.sibling",
                    "other.example##.other",
                    "document.example##.doc",
                    "ignored.example##.keep",
                    "@@||ads.example.org^$elemhide",
                    "@@||other.example/specific/path$specifichide,domain=restricted.example",
                    "@@||other.example^$ehide,replace=/a$/b/",
                    "@@||ads.example.org^$shide",
                    "@@|https://document.example/path$document,subdocument",
                    "@@||ignored.example^$generichide",
                    "@@||ignored.example^$~elemhide",
                    "@@||ads.example.org^$elemhide",
                ]
            )
        )
        self.assertEqual(
            rules,
            {
                "example.org": [".parent"],
                "ignored.example": [".keep"],
                "notads.example.org": [".sibling"],
            },
        )
        self.assertEqual(
            disabled, ["ads.example.org", "document.example", "other.example"]
        )

    def test_unrepresentable_exception_and_directive_fail_closed(self):
        for line in (
            "@@*$elemhide",
            "@@/example/$specifichide",
            "@@||example.*^$specifichide",
            "@@||example.org$elemhide",
            "!#include nested.txt",
        ):
            with self.subTest(line=line), self.assertRaises(ValueError):
                extract_rules(f"example.org##.ad\n{line}")

    def test_cli_writes_deterministic_json_with_provenance(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            input_file = root / "input.txt"
            data = (
                b"[Adblock Plus 2.0]\n! Version: 42\n! Commit: abc\n"
                b"! Last modified: yesterday\n"
                b"z.example##.z\na.example##.b\na.example##.a\na.example##.a\n"
                b"@@||disable.example^$elemhide\n"
            )
            input_file.write_bytes(data)
            args = [sys.executable, str(SCRIPT), str(input_file), "--output-dir"]
            first, second = root / "first", root / "second"
            for dest in (first, second):
                subprocess.run([*args, str(dest)], check=True)
            self.assertEqual(
                (first / "cosmetic-rules.json").read_text(),
                '{\n  "a.example": [\n    ".a",\n    ".b"\n  ],\n  "z.example": [\n    ".z"\n  ]\n}\n',
            )
            self.assertEqual(
                json.loads((first / "disabled-domains.json").read_text()),
                ["disable.example"],
            )
            self.assertEqual(
                json.loads((first / "provenance.json").read_text()),
                {
                    "version": "42",
                    "commit": "abc",
                    "last_modified": "yesterday",
                    "input_sha256": hashlib.sha256(data).hexdigest(),
                },
            )
            for path in first.iterdir():
                self.assertEqual(path.read_bytes(), (second / path.name).read_bytes())

            # A future list with an unknown exception must fail before replacing
            # the last successful output.
            old_rules = (first / "cosmetic-rules.json").read_bytes()
            input_file.write_text("@@*$elemhide\n", encoding="utf-8")
            result = subprocess.run([*args, str(first)], capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"cannot scope cosmetic disabling exception", result.stderr)
            self.assertEqual((first / "cosmetic-rules.json").read_bytes(), old_rules)

    def test_bundled_list_contains_reddit_feed_selector(self):
        rules = json.loads((ASSETS / "cosmetic-rules.json").read_text())
        disabled = json.loads((ASSETS / "disabled-domains.json").read_text())
        self.assertIn("shreddit-ad-post", rules["reddit.com"])
        self.assertFalse(
            any(
                "reddit.com" == host or "reddit.com".endswith("." + host)
                for host in disabled
            )
        )


if __name__ == "__main__":
    unittest.main()
