import hashlib
import json
import resource
import subprocess
import sys
import tempfile
import tracemalloc
import unittest
from pathlib import Path

from update_cosmetic_rules import extract_rules, provenance, write_json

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

    def test_skipped_lines_do_not_accumulate_during_extraction(self):
        text = "! ordinary comment in a local snapshot\r\n" * 50000 + "example.org##.ad"
        tracemalloc.start()
        try:
            result = extract_rules(text)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        self.assertEqual(result, ({"example.org": [".ad"]}, []))
        self.assertLess(peak, 1024 * 1024)

    def test_unicode_separators_do_not_split_rules_or_end_comments(self):
        for separator in ("\u0085", "\u2028", "\u2029"):
            for newline in ("\n", "\r\n", "\r"):
                with self.subTest(separator=repr(separator), newline=repr(newline)):
                    selector = f'[data-label="First{separator}Second"]'
                    text = newline.join(
                        (
                            f"! comment{separator}other.example##.ordinary",
                            f"site.example##{selector}",
                            "site.example##.banner",
                        )
                    )
                    self.assertEqual(
                        extract_rules(text),
                        ({"site.example": [".banner", selector]}, []),
                    )

    def test_exact_cosmetic_exceptions_are_global_and_order_independent(self):
        rules, _ = extract_rules(
            "first.example##.ad\n"
            "elsewhere.example#@#.ad\n"
            "second.example##.ad\n"
            "~first.example#@#.excluded-exception\n"
            "first.example##.excluded-exception\n"
            "first.example##.generic-exception\n"
            "#@#.generic-exception\n"
            "first.example##.ad-banner\n"
            "! first.example#@#.ad-banner\n"
            "first.example##.unsupported-exception\n"
            "example.*#@#.unsupported-exception\n"
        )
        self.assertEqual(rules, {"first.example": [".ad-banner"]})

    def test_nonbreaking_spaces_do_not_change_which_selector_is_emitted(self):
        text = (
            "site.example##.card\u00a0\n"
            "site.example##\u00a0.banner\n"
            "site.example## \t.sponsor\t \n"
            "other.example#@#.sponsor\u00a0\n"
            'site.example##[title="Ad\u00a0label"]\n'
        )
        self.assertEqual(
            extract_rules(text),
            ({"site.example": [".sponsor", '[title="Ad\u00a0label"]']}, []),
        )

    def test_delimiters_in_attribute_values_are_part_of_the_selector(self):
        selector = '[data-label="#@#"]'
        self.assertEqual(
            extract_rules(f"sample.example##{selector}"),
            ({"sample.example": [selector]}, []),
        )
        self.assertEqual(
            extract_rules(f"sample.example##{selector}\nsample.example#@#{selector}"),
            ({}, []),
        )

    def test_native_selectors_and_unsupported_extensions(self):
        supported = [
            "shreddit-ad-post",
            "*",
            "*:where(.card, div.banner) > span#footer.ad",
            '.feed > div[data-label="Promoted"]',
            r'[data-context*="\"promoted\":true"]',
            "[data-label='a:b']",
            ".card:has(> .sponsor):not(.visible)",
            ".feed:is(.home, .popular) > :nth-child(2n + 1)",
            ".card:has(.sponsor:not(.visible))",
            "#a, #b",
            "[class^=ads i]",
            "." + "a" * 1023,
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
            "example.org##.parent\n"
            "ads.example.org##.child\n"
            "deep.ads.example.org##.deep\n"
            "nested.deep.ads.example.org##.nested\n"
            "ads.example.org.other.test##.not-a-parent\n"
            "notads.example.org##.sibling\n"
            "other.example##.other\n"
            "document.example##.doc\n"
            "ignored.example##.keep\n"
            "@@||ads.example.org^$elemhide\n"
            "@@||other.example/specific/path$specifichide,domain=restricted.example\n"
            "@@||other.example^$ehide,replace=/a$/b/\n"
            "@@||ads.example.org^$shide\n"
            "@@|https://document.example/path$document,subdocument\n"
            "@@||ignored.example^$generichide\n"
            "@@||ignored.example^$~elemhide\n"
            "@@||ads.example.org^$elemhide\n"
        )
        self.assertEqual(
            rules,
            {
                "ads.example.org.other.test": [".not-a-parent"],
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

    def test_writing_many_selectors_does_not_buffer_the_whole_json(self):
        rules = {"ads.example": [f".sponsor-{i}" for i in range(50_000)]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "rules.json"
            tracemalloc.start()
            try:
                write_json(path, rules)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            self.assertGreater(path.stat().st_size, 1024 * 1024)
            self.assertLess(peak, 256 * 1024)
            self.assertEqual(json.loads(path.read_bytes()), rules)

    def test_provenance_keeps_first_fields_and_hashes_the_complete_input(self):
        partial = (
            b"! Version: first\r! Version: second\nsite.example##.ad\r\n! Commit: abc"
        )
        for ending, extra in (
            (b"", {}),
            (
                b"\n! Last modified: late\r! Commit: ignored\nsite.example##.footer",
                {"last_modified": "late"},
            ),
        ):
            with self.subTest(ending=ending):
                data = partial + ending
                self.assertEqual(
                    provenance(data, data.decode()),
                    {
                        "input_sha256": hashlib.sha256(data).hexdigest(),
                        "version": "first",
                        "commit": "abc",
                        **extra,
                    },
                )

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

            # Metadata describes the same list; the digest identifies the exact bytes.
            for newline in (b"\r\n", b"\r"):
                with self.subTest(newline=newline):
                    source = data.replace(b"\n", newline)
                    input_file.write_bytes(source)
                    subprocess.run([*args, str(second)], check=True)
                    expected = json.loads((first / "provenance.json").read_bytes())
                    expected["input_sha256"] = hashlib.sha256(source).hexdigest()
                    self.assertEqual(
                        json.loads((second / "provenance.json").read_bytes()), expected
                    )
                    for name in ("cosmetic-rules.json", "disabled-domains.json"):
                        self.assertEqual(
                            (first / name).read_bytes(), (second / name).read_bytes()
                        )

            # A future list with an unknown exception must fail before replacing
            # the last successful output.
            old_rules = (first / "cosmetic-rules.json").read_bytes()
            input_file.write_text("@@*$elemhide\n", encoding="utf-8")
            result = subprocess.run(
                [*args, str(first)], check=False, capture_output=True
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"cannot scope cosmetic disabling exception", result.stderr)
            self.assertEqual((first / "cosmetic-rules.json").read_bytes(), old_rules)

    def test_output_alias_of_input_is_rejected_before_writing_any_assets(self):
        for alias in ("direct", "symlink", "hardlink"):
            with self.subTest(alias=alias), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                output = root / "assets"
                output.mkdir()
                last_output = output / "provenance.json"
                source = last_output if alias == "direct" else root / "list.txt"
                original = b"reddit.com##shreddit-ad-post\n"
                source.write_bytes(original)
                if alias == "symlink":
                    last_output.symlink_to(source)
                elif alias == "hardlink":
                    last_output.hardlink_to(source)
                result = subprocess.run(
                    [sys.executable, SCRIPT, source, "--output-dir", output],
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(
                    "output would overwrite the input snapshot", result.stderr
                )
                self.assertEqual(source.read_bytes(), original)
                self.assertEqual(list(output.iterdir()), [last_output])

    def test_empty_or_unusable_refresh_preserves_all_previous_assets(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "list.txt"
            output = Path(tmp) / "assets"
            args = [sys.executable, SCRIPT, source, "--output-dir", output]
            source.write_text(
                "reddit.com##shreddit-ad-post\n@@||ads.example^$elemhide\n"
            )
            subprocess.run(args, check=True)
            previous = {path.name: path.read_bytes() for path in output.iterdir()}
            for body in ("", "<html>Service unavailable</html>", "##.generic-only\n"):
                with self.subTest(body=body):
                    source.write_text(body)
                    result = subprocess.run(args, capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(
                        "no supported site-specific cosmetic rules", result.stderr
                    )
                    self.assertEqual(
                        {p.name: p.read_bytes() for p in output.iterdir()}, previous
                    )

    def test_directory_at_last_output_leaves_earlier_assets_unchanged(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, output = root / "list.txt", root / "assets"
            args = [sys.executable, SCRIPT, source, "--output-dir", output]
            source.write_text("example.org##.old\n@@||old.example^$elemhide\n")
            subprocess.run(args, check=True)
            provenance = output / "provenance.json"
            provenance.unlink()
            provenance.mkdir()
            (provenance / "keep").write_bytes(b"keep this directory")
            old = {p: p.read_bytes() for p in output.iterdir() if p.is_file()}
            source.write_text("example.org##.new\n@@||new.example^$elemhide\n")
            result = subprocess.run(args, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(
                f"expected an output file, found a directory: {provenance}",
                result.stderr,
            )
            self.assertEqual({p: p.read_bytes() for p in old}, old)
            self.assertEqual((provenance / "keep").read_bytes(), b"keep this directory")

    def test_failed_asset_write_preserves_the_complete_previous_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, output = root / "list.txt", root / "assets"
            args = [sys.executable, SCRIPT, source, "--output-dir", output]
            source.write_text("reddit.com##shreddit-ad-post\n")
            subprocess.run(args, check=True)
            previous = {p.name: p.read_bytes() for p in output.iterdir()}
            source.write_text(
                "example.org##.new\n"
                + "".join(f"@@||domain{i}.example^$elemhide\n" for i in range(65))
            )
            result = subprocess.run(
                args,
                capture_output=True,
                text=True,
                preexec_fn=lambda: resource.setrlimit(
                    resource.RLIMIT_FSIZE, (512, 512)
                ),
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("File too large", result.stderr)
            self.assertEqual(
                {p.name: p.read_bytes() for p in output.iterdir()}, previous
            )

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
