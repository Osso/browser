import unittest

from presenter_lifetime_check import (
    CYCLES,
    both_surfaces_presented_repeatedly,
    first_presenter_error,
    measure_buffers,
    measure_churn,
)


class PresenterFrameEvidenceTest(unittest.TestCase):
    def test_frame_and_event_failures_report_the_first_diagnostic(self):
        frame = "Failed to render frame: view has no surface"
        event = "[ERROR browser::presenter] presenter events: broken pipe"
        healthy = "[INFO browser::stats] present: 60.0 frames/s, 0.1 ms/frame"
        self.assertIsNone(first_presenter_error(healthy))
        for first, second in ((frame, event), (event, frame)):
            with self.subTest(first=first):
                self.assertEqual(
                    first_presenter_error("\n".join((healthy, first, second))), first
                )

    def test_startup_imports_do_not_count_toward_the_resize_check(self):
        imports = "".join(
            f"zwp_linux_buffer_params_v1#3.created(new id wl_buffer#{i})\n"
            for i in range(4, 4 + CYCLES)
        )
        resize = "xdg_toplevel#5.configure(900, 700, array[0])\n"
        check = "DMA-BUF imports during resize and tab churn"
        self.assertFalse(measure_churn(imports, resize)[check])
        self.assertTrue(measure_churn("", resize + imports)[check])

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
