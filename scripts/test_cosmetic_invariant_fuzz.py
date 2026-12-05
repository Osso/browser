"""Deterministic EasyList fragment grammar checked against the offline contract."""

import random
import unittest

from update_cosmetic_rules import extract_rules

SEEDS = 4096
HOSTS = ("example.org", "xn--bcher-kva.example", "ad-site.test")
SELECTORS = (".ad", "#sponsor", "div > .banner", '[title="広告\u2028ad"]')
ENDINGS = ("\r", "\n", "\r\n")


def unsupported_line(rng, host):
    """Each alternative is invalid for the documented conservative subset."""
    return rng.choice((
        "##.generic",
        f"{host},~child.{host}##.excluded",
        f"{host},*.example##.wildcard",
        f"{host},bücher.example##.idn",
        f"{host},##.empty-domain",
        f"{host}##.ad:has-text(Promotion)",
        f"{host}#?#.ad:contains(Promotion)",
        f"{host}##+js(remove-node-text, script, test)",
        f"{host}##.ad::before",
        f"{host}##.ad{{color:red}}",
        f"{host}##." + "a" * 1024,
        f"{host}##.ad\u00a0",
        f"{host}##",
        f"! comment\u2028{host}##.comment",
        "[Adblock Plus 2.0]",
        f"||{host}/ads$image",
        "",
    ))


def snapshot(rng, lines):
    rng.shuffle(lines)
    return "".join(line + rng.choice(ENDINGS) for line in lines)


class CosmeticInvariantFuzz(unittest.TestCase):
    def test_easylist_fragments_and_exact_exceptions(self):
        for seed in range(1, SEEDS + 1):
            rng = random.Random(seed)
            host = rng.choice(HOSTS)
            child = f"child.{host}"
            selector = rng.choice(SELECTORS)
            lines = [
                f"{host}##{selector}",
                f"{child}## {selector}\t",
                f"unrelated.test##{selector}",
                f"{host}##.keep",
                unsupported_line(rng, host),
            ]
            raw = snapshot(rng, lines)
            expected = {
                host: sorted([selector, ".keep"]),
                child: [selector],
                "unrelated.test": [selector],
            }
            with self.subTest(seed=seed, raw=raw):
                self.assertEqual(extract_rules(raw), (expected, []))
            # The documented #@# behavior is global, not only domain-local.
            excepted = snapshot(rng, lines + [f"{host}#@#\t{selector} "])
            with self.subTest(seed=seed, raw=excepted):
                self.assertEqual(extract_rules(excepted), ({host: [".keep"]}, []))
