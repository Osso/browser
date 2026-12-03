import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image

import links_check
from seat import FIXTURES, serve_fixtures


@unittest.skipUnless(
    (links_check.ROOT / "target/release/browser").is_file(),
    "requires the release browser",
)
class LinkEvidenceTest(unittest.TestCase):
    def test_target_blank_must_navigate_its_new_tab_to_the_intended_page(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixtures = root / "fixtures"
            fixtures.mkdir()
            for filename in ("favicon.png", "plain.html"):
                shutil.copyfile(FIXTURES / filename, fixtures / filename)
            links = (FIXTURES / "links.html").read_text()
            (fixtures / "links.html").write_text(
                links.replace('href="/target.html"', 'href="/plain.html"')
            )
            out = root / "seat"
            result = subprocess.run(
                [sys.executable, "-O", __file__, "--fixture", str(fixtures), str(out)],
                capture_output=True,
                text=True,
                check=False,
                timeout=60,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertRegex(
                result.stderr, r"expected Opened event 1 .*?/target\.html;"
            )
            self.assertRegex(
                (out / "app.log").read_text(),
                r'Uri \{ tab: [1-9]\d*, uri: "http://127\.0\.0\.1:\d+/plain\.html"',
            )
            self.assertNotIn("PASS", result.stdout)

    def test_optimized_probe_rejects_a_different_favicon(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixtures = root / "fixtures"
            fixtures.mkdir()
            shutil.copyfile(FIXTURES / "links.html", fixtures / "links.html")
            with Image.open(FIXTURES / "favicon.png") as original:
                image = original.convert("RGBA")
            image.putpixel((0, 0), (255, 0, 0, 255))
            image.save(fixtures / "favicon.png")
            out = root / "seat"
            result = subprocess.run(
                [sys.executable, "-O", __file__, "--fixture", str(fixtures), str(out)],
                capture_output=True,
                text=True,
                check=False,
                timeout=60,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("unexpected favicon bytes", result.stderr)
            self.assertIn("first=Some([0, 0, 255, 255])", (out / "app.log").read_text())
            self.assertNotIn("PASS", result.stdout)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--fixture"]:
        fixture = Path(sys.argv[2])
        os.environ["HOME"] = str(fixture.parent)
        links_check.serve_fixtures = lambda: serve_fixtures(fixture)
        del sys.argv[1:3]
        links_check.main()
    else:
        unittest.main()
