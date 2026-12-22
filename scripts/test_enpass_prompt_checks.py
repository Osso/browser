"""Run the Enpass prompt guards with optimized Python and synthetic inputs."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from PIL import Image, ImageDraw, ImageFont

from enpass_check import (
    CHOOSER_HEADING,
    agreed_code,
    chooser_problems,
    click_prompt_button,
    pairing_code,
    prompt_text,
    read_pairing_code,
    require_browser_chooser_window,
    require_no_chooser,
    wait_chooser,
    wait_prompt,
)
from security_key_check import wait_chooser as wait_security_key_chooser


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
            wait_prompt(seat, "prompt", url, "PASSKEY SIGN-IN")
        prompt_text.return_value = "PASSKEY SIGN-IN " + url
        check.assertEqual(wait_prompt(seat, "prompt", url, "PASSKEY SIGN-IN"), image)
        with (
            patch("enpass_check.read_pairing_code", return_value="14c4e32b"),
            check.assertRaisesRegex(AssertionError, "Browser=14cde32b, Enpass=14c4e32b"),
        ):
            wait_prompt(
                seat, "prompt", url, "PASSKEY SIGN-IN", code="14cde32b"
            )
        prompt_text.return_value = "SAVE PASSKEY http://localhost: 46345"
        local = "http://localhost:46345/"
        check.assertEqual(wait_prompt(seat, "save", local, "SAVE PASSKEY"), image)
        with check.assertRaisesRegex(AssertionError, "origin"):
            wait_prompt(seat, "save", "http://localhost:4634/", "SAVE PASSKEY")

    valid_chooser = (
        "Choose a sign-in method\n"
        f"{url}\n"
        "Browser code: 69cocadc\n"
        "Enpass USB security key Cancel\n"
    )
    check.assertEqual(chooser_problems(valid_chooser, url), ([], "69c0cadc"))
    posed_lines, _ = chooser_problems(
        "Choose a sign-in method\n"
        f"{url} Browser code: 69c0cadc\n"
        "Enpass USB security key Cancel\n",
        url,
    )
    check.assertTrue(posed_lines)
    seat.run.return_value = json.dumps(
        [{"app_id": "browser", "id": 1, "title": "Test"}]
    )
    check.assertEqual(
        require_browser_chooser_window(seat),
        {"app_id": "browser", "id": 1, "title": "Test"},
    )
    with (
        patch("enpass_check.focus"),
        patch.object(seat, "screenshot", return_value=image),
        patch("enpass_check.chooser_text", return_value=valid_chooser),
    ):
        check.assertEqual(wait_chooser(seat, "chooser", url), (image, "69c0cadc"))
    with (
        patch("enpass_check.focus"),
        patch.object(seat, "screenshot", return_value=image),
        patch(
            "enpass_check.chooser_text",
            return_value=valid_chooser.replace("69cocadc", "69c0cad"),
        ),
        check.assertRaisesRegex(AssertionError, "Invalid Browser code"),
    ):
        wait_chooser(seat, "chooser", url)
    seat.run.return_value = json.dumps(
        [
            {"id": 1, "title": CHOOSER_HEADING},
            {"id": 2, "title": CHOOSER_HEADING},
        ]
    )
    with (
        patch("enpass_check.focus"),
        check.assertRaisesRegex(AssertionError, "found 2"),
    ):
        wait_chooser(seat, "chooser", url)
    security_seat = Mock()
    security_seat.run.return_value = json.dumps(
        [{"app_id": "browser", "id": 3, "title": "Security key test RP"}]
    )
    with (
        patch("security_key_check.focus_app"),
        patch.object(security_seat, "screenshot", return_value=image),
        patch("security_key_check.chooser_text", return_value=valid_chooser),
    ):
        check.assertEqual(
            wait_security_key_chooser(
                security_seat, "security-chooser", url, timeout=1
            ),
            image,
        )
    with (
        patch("security_key_check.focus_app"),
        patch.object(security_seat, "screenshot", return_value=image),
        patch("security_key_check.chooser_text", return_value="incomplete"),
        patch("security_key_check.time.monotonic", side_effect=[0, 0, 11]),
        patch("security_key_check.time.sleep"),
        check.assertRaisesRegex(AssertionError, "in-window provider chooser"),
    ):
        wait_security_key_chooser(
            security_seat, "security-chooser", url, timeout=10
        )


class PromptChecks(unittest.TestCase):
    def test_chooser_requires_own_lines_and_buttons(self):
        origin = "https://fixture.example"
        valid = (
            f"{CHOOSER_HEADING}\n{origin}\n"
            "Browser code: 69cocadc\n"
            "Enpass USB security key Cancel\n"
        )
        self.assertEqual(chooser_problems(valid, origin), ([], "69c0cadc"))
        unspaced = valid.replace("USB security key", "USBsecuritykey")
        self.assertEqual(chooser_problems(unspaced, origin), ([], "69c0cadc"))
        joined, _ = chooser_problems(
            f"{CHOOSER_HEADING}\n{origin} Browser code: 69c0cadc\n"
            "Enpass USB security key Cancel\n",
            origin,
        )
        self.assertIn("origin", " ".join(joined))
        self.assertIn("Browser code", " ".join(joined))
        missing_button, _ = chooser_problems(
            f"{CHOOSER_HEADING}\n{origin}\n"
            "Browser code: 69c0cadc\n"
            "Enpass cancellation test\n"
            "Enpass USB security key\n",
            origin,
        )
        self.assertIn("Cancel", " ".join(missing_button))
        short_code, _ = chooser_problems(
            f"{CHOOSER_HEADING}\n{origin}\n"
            "Browser code: 6624570\n"
            "Enpass USB security key Cancel\n",
            origin,
        )
        self.assertIn("Invalid Browser code", " ".join(short_code))
        extra_code_text, _ = chooser_problems(
            f"{CHOOSER_HEADING}\n{origin}\n"
            "Browser code: deadbeef extra\n"
            "Enpass USB security key Cancel\n",
            origin,
        )
        self.assertIn("own line", " ".join(extra_code_text))

    def test_chooser_requires_one_browser_window_and_no_separate_window(self):
        seat = Mock()
        browser = {"app_id": "browser", "id": 1, "title": "Test"}
        seat.run.return_value = json.dumps([browser])
        self.assertEqual(require_browser_chooser_window(seat), browser)
        seat.run.return_value = json.dumps([browser, {**browser, "id": 2}])
        with self.assertRaisesRegex(AssertionError, "found 2"):
            require_browser_chooser_window(seat)
        seat.run.return_value = json.dumps(
            [browser, {"id": 3, "title": CHOOSER_HEADING}]
        )
        with self.assertRaisesRegex(AssertionError, "separate provider chooser"):
            require_browser_chooser_window(seat)
        seat.run.return_value = json.dumps([{"id": 3, "title": "Security key"}])
        with self.assertRaisesRegex(AssertionError, "Expected one Browser window"):
            require_browser_chooser_window(seat)

    def test_no_chooser_checks_browser_overlay_and_restores_focus(self):
        origin = "https://fixture.example"
        seat = Mock()
        browser = {"app_id": "browser", "id": 1, "title": "Test"}
        enpass = {"app_id": "enpass-gui", "id": 2, "title": "Enpass Vault"}
        focused = [2]

        def run(*command, **_):
            if "windows" in command:
                return json.dumps([browser, enpass])
            if "focused-window" in command:
                return json.dumps({"id": focused[0]})
            if "focus-window" in command:
                focused[0] = int(command[command.index("--id") + 1])
                return ""
            raise AssertionError(command)

        seat.run.side_effect = run
        with (
            patch("enpass_check.time.sleep"),
            patch.object(seat, "screenshot", return_value=Path("no-chooser.png")),
            patch.object(seat, "text", return_value="SAVE PASSKEY"),
        ):
            require_no_chooser(seat, "platform registration")
        self.assertEqual(focused[0], 2)
        with (
            patch("enpass_check.time.sleep"),
            patch.object(seat, "screenshot", return_value=Path("chooser.png")),
            patch.object(
                seat,
                "text",
                return_value=f"{CHOOSER_HEADING}\n{origin}\nBrowser code: deadbeef\n",
            ),
            self.assertRaisesRegex(AssertionError, "Unexpected provider chooser"),
        ):
            require_no_chooser(seat, "platform registration")
        self.assertEqual(focused[0], 2)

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
        for reads, expected in [
            (["d05479\u00a2ee", "dO5479ee", "d05479ee"], "d05479ee"),
            (["d1441aeS5", "d1441ae5", "d1447ae5"], None),
            (["d05479ee"], None),
        ]:
            texts = [f"Browser code: {read}" for read in reads]
            self.assertEqual(agreed_code(texts), expected)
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
