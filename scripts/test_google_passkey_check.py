import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from google_passkey_check import prepare_profile, reached_settings


class GoogleAcceptanceTest(unittest.TestCase):
    def test_chooser_visibility_requires_browser_overlay_content(self):
        from google_enpass_seat import GOOGLE_ORIGIN, chooser_visible

        seat = Mock()
        seat.run.return_value = json.dumps(
            [{"app_id": "browser", "id": 1, "title": "Google sign-in"}]
        )
        valid = (
            "Choose a sign-in method\n"
            f"{GOOGLE_ORIGIN}\n"
            "Browser code: deadbeef\n"
            "Enpass USB security key Cancel\n"
        )
        with (
            patch.object(seat, "screenshot", return_value=Path("chooser.png")),
            patch.object(seat, "text", return_value=valid),
        ):
            self.assertTrue(chooser_visible(seat))
        with (
            patch.object(seat, "screenshot", return_value=Path("chooser.png")),
            patch.object(seat, "text", return_value=valid.replace("Cancel\n", "")),
        ):
            self.assertFalse(chooser_visible(seat))
        seat.run.return_value = json.dumps(
            [
                {"app_id": "browser", "id": 1, "title": "Google sign-in"},
                {"id": 2, "title": "Choose a sign-in method"},
            ]
        )
        with self.assertRaisesRegex(AssertionError, "separate provider chooser"):
            chooser_visible(seat)

    def test_google_error_is_reported_without_account_or_challenge_text(self):
        from google_enpass_seat import google_step

        self.assertEqual(
            google_step(
                "2-Step Verification\nuser@example.test\nThere was a problem\nTry another way"
            ),
            "Google displayed “There was a problem.”",
        )
        self.assertEqual(
            google_step("One-time code: 123456"),
            "No recognized Google step was visible.",
        )

    def test_only_protected_result_in_throwaway_profile_counts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env, session = prepare_profile(root, root / "owner.sock")
            self.assertEqual(Path(env["XDG_DATA_HOME"]), root / "data")
            self.assertEqual(
                (root / "state/enpass-gui/socket").readlink(), root / "owner.sock"
            )
            self.assertFalse(reached_settings(session))
            record = json.loads(session.read_text())
            tab = record["windows"][0]["tabs"][0]
            for url, title, accepted in [
                ("https://accounts.google.com/", "There was a problem", False),
                (
                    "https://myaccount.google.com/intro/signinoptions/passkeys",
                    "Passkeys",
                    False,
                ),
                (
                    "https://myaccount.google.com/signinoptions/passkeys",
                    "Google sign-in",
                    False,
                ),
                (
                    "https://myaccount.google.com.evil.test/signinoptions/passkeys",
                    "Passkeys",
                    False,
                ),
                (
                    "https://myaccount.google.com/u/0/signinoptions/passkeys",
                    "Passkeys and security keys",
                    True,
                ),
            ]:
                tab.update(url=url, title=title)
                session.write_text(json.dumps(record))
                self.assertEqual(reached_settings(session), accepted, url)
