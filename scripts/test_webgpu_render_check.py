import tempfile
import unittest
from pathlib import Path

from PIL import Image
from webgpu_render_check import GREEN, RED, wait_for_frame


class ScreenshotSeat:
    def __init__(self, path, status):
        self.path = path
        self.status = status

    def screenshot(self, _name):
        return self.path

    def text(self, _image):
        return self.status

    def alive(self):
        return True


class RenderProofTest(unittest.TestCase):
    def test_success_text_cannot_replace_the_rendered_color(self):
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "after.png"
            Image.new("RGB", (1280, 720), RED).save(image)
            seat = ScreenshotSeat(image, "PASS GREEN")
            with self.assertRaisesRegex(RuntimeError, r"RGB \[\(255, 0, 0\)\]"):
                wait_for_frame(seat, "after", "PASS GREEN", GREEN, 0)

    def test_failure_status_cannot_be_accepted_even_with_correct_color(self):
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "before.png"
            Image.new("RGB", (1280, 720), RED).save(image)
            seat = ScreenshotSeat(image, "FAIL ADAPTER TIMEOUT")
            with self.assertRaisesRegex(RuntimeError, "FAIL ADAPTER TIMEOUT"):
                wait_for_frame(seat, "before", "READY RED", RED, 0)


if __name__ == "__main__":
    unittest.main()
