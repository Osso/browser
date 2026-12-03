import unittest

from PIL import Image

from probe_presented_frame import expected_frame, locate_frame


class PresentedFrameTest(unittest.TestCase):
    def test_locates_each_full_frame_at_a_nonzero_offset(self):
        for pattern in (False, True):
            with self.subTest(pattern=pattern):
                expected = expected_frame(pattern)
                screen = Image.new("RGB", (250, 150))
                screen.paste(expected, (37, 22))
                self.assertEqual(
                    locate_frame(screen, expected, pattern), (37, 22, 133, 86)
                )

    def test_rejects_bad_quadrants_even_if_center_pixel_matches(self):
        expected = expected_frame(True)
        for shape in (expected.transpose(Image.Transpose.TRANSPOSE), expected.copy()):
            shape.putpixel((1, 1), (255, 255, 0))
            screen = Image.new("RGB", (160, 120))
            screen.paste(shape, (0, 0))
            self.assertIsNone(locate_frame(screen, expected, True))

    def test_control_is_not_a_pattern(self):
        self.assertIsNone(
            locate_frame(expected_frame(False), expected_frame(True), True)
        )
