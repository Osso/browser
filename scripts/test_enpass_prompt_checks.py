"""Run the Enpass prompt guards with optimized Python and synthetic inputs."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from PIL import Image, ImageDraw, ImageFont

from enpass_check import (
    click_prompt_button,
    pairing_code,
    prompt_text,
    read_pairing_code,
    wait_chooser,
    wait_prompt,
)


def exercise_prompt_guards(root):
    seat = Mock()
    image = root / "prompt.png"
    button = Image.new("RGB", (160, 42), "black")
    ImageDraw.Draw(button).text(
        (10, 4), "Deny", fill="white", font=ImageFont.truetype("DejaVuSans.ttf", 24)
    )
    button.save(image)
    check = unittest.TestCase()
    with check.assertRaisesRegex(AssertionError, "Approve"):
        click_prompt_button(seat, image, "Approve", "160x42+0+0", (80, 21))
    seat.click.assert_not_called()
    click_prompt_button(seat, image, "Deny", "160x42+0+0", (80, 21))
    seat.click.assert_called_once_with(80, 21)

    url = "https://fixture.example"
    with (
        patch("enpass_check.focus"),
        patch("enpass_check.wait_text", return_value=image),
        patch("enpass_check.prompt_text") as prompt_text,
    ):
        prompt_text.return_value = "PASSKEY SIGN-IN https://other.example"
        with check.assertRaisesRegex(AssertionError, "origin"):
            wait_prompt(seat, "prompt", url)
        prompt_text.return_value = "PASSKEY SIGN-IN " + url
        check.assertEqual(wait_prompt(seat, "prompt", url), image)
        with (
            patch("enpass_check.read_pairing_code", return_value="14c4e32b"),
            check.assertRaisesRegex(AssertionError, "Browser=14cde32b, Enpass=14c4e32b"),
        ):
            wait_prompt(seat, "prompt", url, code="14cde32b")
        prompt_text.return_value = "SAVE PASSKEY http://localhost: 46345"
        local = "http://localhost:46345/"
        check.assertEqual(wait_prompt(seat, "save", local, "SAVE PASSKEY"), image)
        with check.assertRaisesRegex(AssertionError, "origin"):
            wait_prompt(seat, "save", "http://localhost:4634/", "SAVE PASSKEY")

    seat.run.return_value = (
        '[{"title":"Choose a sign-in method"},{"title":"Choose a sign-in method"}]'
    )
    with check.assertRaisesRegex(AssertionError, "found 2"):
        wait_chooser(seat, "chooser", url)


class PromptChecks(unittest.TestCase):
    def test_expanded_pairing_heading_is_visible(self):
        with tempfile.TemporaryDirectory() as directory:
            image = Path(directory) / "pair.png"
            frame = Image.new("RGB", (1280, 720), "black")
            ImageDraw.Draw(frame).text(
                (560, 138),
                "PAIR BROWSER",
                anchor="lt",
                fill="white",
                font=ImageFont.truetype("DejaVuSans.ttf", 12),
            )
            frame.save(image)
            self.assertIn("PAIR BROWSER", prompt_text(image))

    def test_dark_pairing_code(self):
        with tempfile.TemporaryDirectory() as directory:
            image = Path(directory) / "pair.png"
            frame = Image.new("RGB", (460, 150), "#2b2d30")
            ImageDraw.Draw(frame).text(
                (80, 50), "Browser code: a06665ce", fill="white",
                font=ImageFont.truetype("DejaVuSans.ttf", 14),
            )
            frame.save(image)
            with patch("enpass_check.PROMPT_REGION", (0, 0, 460, 150)):
                self.assertEqual(
                    read_pairing_code(image, "Browser code: a0D6665ce"), "a06665ce"
                )

    def test_disagreeing_reads_do_not_select_the_expected_code(self):
        with patch(
            "enpass_check.prompt_text",
            side_effect=["Browser code: ecddbbeb", "Browser code: ecddbeeb"],
        ):
            with self.assertRaisesRegex(AssertionError, "consensus"):
                read_pairing_code("fixture.png", "Browser code: ecddb6eb")

    def test_chooser_code_requires_all_eight_digits(self):
        self.assertEqual(pairing_code("browser code: 69cocadc"), "69c0cadc")
        self.assertEqual(pairing_code("Browser code: lI23abcd"), "1123abcd")
        with self.assertRaisesRegex(AssertionError, "Browser code"):
            pairing_code("Browser code: a0D6665ce")
        self.assertEqual(pairing_code("Browser code: 662f4570"), "662f4570")
        with self.assertRaisesRegex(AssertionError, "Browser code"):
            pairing_code("Browser code: 6624570")

    def test_optimized_python_checks_before_clicking(self):
        with tempfile.TemporaryDirectory() as directory:
            subprocess.run(
                [sys.executable, "-O", __file__, directory], check=True, timeout=25
            )


if __name__ == "__main__":
    if len(sys.argv) == 2 and Path(sys.argv[1]).is_dir():
        exercise_prompt_guards(Path(sys.argv[1]))
    else:
        unittest.main()
