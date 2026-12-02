import tempfile
import unittest
from pathlib import Path

from seat import Seat


class ScreenshotTextTest(unittest.TestCase):
    def test_unreadable_image_is_not_a_negative_match(self):
        with tempfile.TemporaryDirectory() as directory:
            missing = Path(directory) / "missing.png"
            for read, args in ((Seat.text, ()), (Seat.find_text, ("Browser",))):
                with self.subTest(reader=read.__name__):
                    with self.assertRaises(RuntimeError) as error:
                        read(missing, *args)
                    self.assertIn(str(missing), str(error.exception))

    def test_valid_blank_image_has_no_text(self):
        with tempfile.TemporaryDirectory() as directory:
            blank = Path(directory) / "blank.pgm"
            blank.write_bytes(b"P5\n128 64\n255\n" + b"\xff" * (128 * 64))
            self.assertEqual(Seat.text(blank).strip(), "")
            self.assertIsNone(Seat.find_text(blank, "Browser"))
