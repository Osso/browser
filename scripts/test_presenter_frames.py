import unittest

from presenter_lifetime_check import both_surfaces_presented_repeatedly, measure_buffers


class PresenterFrameEvidenceTest(unittest.TestCase):
    def test_a_single_frame_on_the_second_surface_is_not_repeated_presentation(self):
        trace = (
            "zwp_linux_buffer_params_v1#3.created(new id wl_buffer#4)\n"
            + " -> wl_surface#5.attach(wl_buffer#4, 0, 0)\n" * 999
            + " -> wl_surface#6.attach(wl_buffer#4, 0, 0)\n"
        )
        _, frames, _ = measure_buffers(trace)
        self.assertEqual(frames, {"5": 999, "6": 1})
        self.assertFalse(both_surfaces_presented_repeatedly(frames))
        _, frames, _ = measure_buffers(
            trace + " -> wl_surface#6.attach(wl_buffer#4, 0, 0)\n"
        )
        self.assertTrue(both_surfaces_presented_repeatedly(frames))
