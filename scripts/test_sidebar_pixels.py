import tempfile
import unittest
from pathlib import Path

from PIL import Image
from sidebar_check import pixels


class SidebarPixelTest(unittest.TestCase):
    def test_offset_crop_preserves_color_channels_and_row_order(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "sidebar.png"
            screen = Image.new("RGBA", (8, 5), (40, 40, 40, 255))
            colors = [
                (55, 173, 255, 255),
                (192, 113, 252, 128),
                (17, 33, 49, 255),
                (127, 0, 71, 255),
            ]
            tile = Image.new("RGBA", (2, 2))
            tile.putdata(colors)
            screen.paste(tile, (5, 2))
            screen.save(path)
            self.assertEqual(pixels(path, (5, 2, 2, 2)), [c[:3] for c in colors])
            self.assertEqual(pixels(path, (4, 2, 1, 1)), [(40, 40, 40)])
