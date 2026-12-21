import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from history_check import history_row_time
from seat import Seat, read_image_text
from sidebar_check import digit, words


class ScreenshotTextTest(unittest.TestCase):
    def test_dark_placeholder_preserves_word_coordinates(self):
        with tempfile.TemporaryDirectory() as directory:
            image = Path(directory) / "unlock.png"
            font = subprocess.check_output(["fc-match", "-f", "%{file}", "sans"], text=True)
            subprocess.run(
                [
                    "magick", "-background", "#2b2d30", "-fill", "#8e9093",
                    "-font", font, "-pointsize", "28", "label:Master password",
                    "-bordercolor", "#2b2d30", "-border", "20", str(image),
                ],
                check=True,
            )
            self.assertIn("Master password", Seat.text(image))
            self.assertIn("Master password", read_image_text(image, crop=image.read_bytes()))
            x, y = Seat.find_text(image, "password")
            self.assertTrue(125 < x < 260 and 20 < y < 60, (x, y))

    def test_unreadable_image_is_not_a_negative_match(self):
        with tempfile.TemporaryDirectory() as directory:
            missing = Path(directory) / "missing.png"
            for read, args in ((Seat.text, ()), (Seat.find_text, ("Browser",))):
                with self.subTest(reader=read.__name__):
                    with self.assertRaises(RuntimeError) as error:
                        read(missing, *args)
                    self.assertIn(str(missing), str(error.exception))

    def test_stalled_ocr_is_stopped_and_names_the_image(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pid_file = root / "pid"
            worker = root / "tesseract"
            worker.write_text(
                f"#!{sys.executable}\nimport os, time\nfrom pathlib import Path\n"
                f"Path({str(pid_file)!r}).write_text(str(os.getpid()))\ntime.sleep(20)\n"
            )
            worker.chmod(0o700)
            image = root / "page.pgm"
            image.write_bytes(b"P5\n128 64\n255\n" + b"\xff" * (128 * 64))
            with (
                patch.dict(
                    os.environ, {"PATH": directory + os.pathsep + os.environ["PATH"]}
                ),
                patch("seat.OCR_TIMEOUT_SECONDS", 1),
            ):
                for read, args in (
                    (Seat.text, ()),
                    (history_row_time, ("Browser",)),
                    (words, ((0, 0, 32, 32),)),
                    (digit, ((0, 0, 32, 32),)),
                ):
                    with self.subTest(reader=read.__name__):
                        with self.assertRaisesRegex(
                            RuntimeError, "OCR timed out"
                        ) as error:
                            read(image, *args)
                        self.assertIn(str(image), str(error.exception))
                        with self.assertRaises(ProcessLookupError):
                            os.kill(int(pid_file.read_text()), 0)

    def test_valid_blank_image_has_no_text(self):
        with tempfile.TemporaryDirectory() as directory:
            blank = Path(directory) / "blank.pgm"
            blank.write_bytes(b"P5\n128 64\n255\n" + b"\xff" * (128 * 64))
            self.assertEqual(Seat.text(blank).strip(), "")
            self.assertIsNone(Seat.find_text(blank, "Browser"))
            self.assertIsNone(history_row_time(blank, "Browser"))
