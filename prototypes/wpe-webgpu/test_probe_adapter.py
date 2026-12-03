import contextlib
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from probe_adapter import (
    check,
    require_device_checkpoint,
    require_page,
    require_same_gpu_processes,
)


def surface_result():
    return {
        "gpuCanvasContext": True,
        "canvasIdentity": True,
        "sameContext": True,
        "configurationBefore": True,
        "textureBefore": "InvalidStateError",
        "competing2d": True,
        "configurationAfter": True,
        "textureAfter": "InvalidStateError",
    }


def canvas_result():
    return {
        "maxTextureDimension2D": 16384,
        "maxBufferSize": 2147483647,
        "htmlCanvas": surface_result(),
        "offscreenCanvas": surface_result(),
        "worker": {
            "status": "tested",
            "capabilities": {
                "offscreenCanvas": True,
                "gpuCanvasContext": True,
                "webgpu": True,
            },
            "surface": surface_result(),
        },
    }


def device_result():
    return {
        "maxTextureDimension2D": 16384,
        "maxBufferSize": 2147483647,
        "requestDevice": {
            "outcome": "resolved",
            "deviceInstance": True,
            "limitsInstance": True,
            "queueInstance": True,
            "stableQueue": True,
            "limits": {"maxTextureDimension2D": 8192, "maxBufferSize": 268435456},
            "before": {
                "bytes": [170, 187, 204, 221, 1, 2, 3, 4, 5, 6, 7, 8, 17, 34, 51, 68],
                "scopeClear": True,
            },
            "badDescriptor": {"bufferInstance": True, "validationError": True},
            "after": {
                "bytes": [
                    170,
                    187,
                    204,
                    221,
                    19,
                    28,
                    37,
                    46,
                    55,
                    64,
                    73,
                    82,
                    17,
                    34,
                    51,
                    68,
                ],
                "scopeClear": True,
            },
            "lost": False,
            "uncapturedErrors": [],
        },
    }


class AdapterProbeTest(unittest.TestCase):
    def test_adapter_only_does_not_require_canvas_or_device(self):
        result = {"maxTextureDimension2D": 16384, "maxBufferSize": 2147483647}
        require_page(result, canvas=False)
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=True)

    def test_all_surface_observations_are_required(self):
        require_page(canvas_result(), canvas=True)
        for name in ("htmlCanvas", "offscreenCanvas", "worker"):
            for observation in surface_result():
                with self.subTest(canvas=name, observation=observation):
                    result = canvas_result()
                    surface = result[name]
                    if name == "worker":
                        surface = surface["surface"]
                    surface[observation] = None
                    with self.assertRaises(RuntimeError):
                        require_page(result, canvas=True)

    def test_numeric_surface_observations_are_not_booleans(self):
        for value in (1, 1.0):
            result = canvas_result()
            result["htmlCanvas"]["sameContext"] = value
            with (
                self.subTest(value=value),
                self.assertRaisesRegex(RuntimeError, "HTMLCanvasElement"),
            ):
                require_page(result, canvas=True)

    def test_worker_without_navigator_gpu_still_checks_its_canvas(self):
        result = canvas_result()
        worker = result["worker"]
        worker["capabilities"]["webgpu"] = False
        require_page(result, canvas=True)
        worker["surface"]["sameContext"] = False
        with self.assertRaisesRegex(RuntimeError, "worker OffscreenCanvas"):
            require_page(result, canvas=True)

    def test_worker_capability_is_not_a_surface_pass(self):
        result = canvas_result()
        result["worker"] = {"status": "unavailable"}
        require_page(result, canvas=True)
        result["worker"] = {
            "status": "unsupported",
            "capabilities": {
                "offscreenCanvas": True,
                "gpuCanvasContext": False,
                "webgpu": False,
            },
        }
        require_page(result, canvas=True)
        result["worker"]["capabilities"]["gpuCanvasContext"] = True
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=True)
        result["worker"] = {"status": "error", "error": "worker timeout"}
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=True)

    def test_device_mode_requires_success(self):
        require_page(device_result(), canvas=False, device=True)
        for result in (
            canvas_result(),
            {"maxTextureDimension2D": 16384, "maxBufferSize": 2147483647},
        ):
            with self.assertRaises(RuntimeError):
                require_page(result, canvas=False, device=True)

    def test_device_checkpoint_requires_initial_transfer_before_validation(self):
        result = device_result()
        del result["requestDevice"]["badDescriptor"]
        del result["requestDevice"]["after"]
        require_device_checkpoint(result)
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=False, device=True)
        result["requestDevice"]["before"]["scopeClear"] = False
        with self.assertRaises(RuntimeError):
            require_device_checkpoint(result)

    def test_device_oracle_requires_granted_limits_and_queue_identity(self):
        for name, value in (
            ("outcome", "rejected"),
            ("deviceInstance", False),
            ("limitsInstance", False),
            ("queueInstance", False),
            ("stableQueue", False),
            ("stableQueue", 1),
            ("limits", {}),
            ("limits", {"maxTextureDimension2D": 8192, "maxBufferSize": 2147483647}),
            ("limits", {"maxTextureDimension2D": 16384, "maxBufferSize": 0}),
            ("limits", {"maxTextureDimension2D": 8192, "maxBufferSize": 268435456.0}),
            ("limits", {"maxTextureDimension2D": 16384, "maxBufferSize": 2147483647}),
        ):
            with self.subTest(name=name, value=value):
                result = device_result()
                result["requestDevice"][name] = value
                with self.assertRaises(RuntimeError):
                    require_page(result, canvas=False, device=True)

    def test_device_oracle_requires_exact_guarded_transfers_in_both_phases(self):
        for phase in ("before", "after"):
            for index in (0, 4, 15):
                with self.subTest(phase=phase, index=index):
                    result = device_result()
                    result["requestDevice"][phase]["bytes"][index] ^= 1
                    with self.assertRaises(RuntimeError):
                        require_page(result, canvas=False, device=True)
            for value in (False, None, 1):
                with self.subTest(phase=phase, scope=value):
                    result = device_result()
                    result["requestDevice"][phase]["scopeClear"] = value
                    with self.assertRaises(RuntimeError):
                        require_page(result, canvas=False, device=True)
        result = device_result()
        result["requestDevice"]["after"] = result["requestDevice"]["before"]
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=False, device=True)
        result = device_result()
        result["requestDevice"]["before"]["bytes"][4] = True
        with self.assertRaises(RuntimeError):
            require_page(result, canvas=False, device=True)

    def test_device_oracle_requires_validation_error_and_continued_health(self):
        for name, value in (
            ("badDescriptor", {"bufferInstance": True, "validationError": False}),
            (
                "badDescriptor",
                {"bufferInstance": True, "validationError": "GPUValidationError"},
            ),
            ("badDescriptor", {"bufferInstance": False, "validationError": True}),
            ("badDescriptor", None),
            ("after", None),
            ("lost", True),
            ("lost", None),
            ("uncapturedErrors", ["GPUValidationError"]),
            ("uncapturedErrors", None),
        ):
            with self.subTest(name=name, value=value):
                result = device_result()
                result["requestDevice"][name] = value
                with self.assertRaises(RuntimeError):
                    require_page(result, canvas=False, device=True)

    def test_device_oracle_requires_same_gpu_process(self):
        before = [{"pid": 123, "Seccomp": 2}]
        require_same_gpu_processes(before, [{"pid": 123, "Seccomp": 2}])
        for other in (
            None,
            [],
            [{"pid": 124, "Seccomp": 2}],
            [{"pid": 123, "Seccomp": 0}],
        ):
            with self.subTest(other=other), self.assertRaises(RuntimeError):
                require_same_gpu_processes(before, other)
        with self.assertRaises(RuntimeError):
            require_same_gpu_processes(None, before)

    def test_combined_mode_requires_both_canvas_and_device_results(self):
        observed = canvas_result() | device_result()
        observed["requestDevice"]["currentTexture"] = {
            "retained": True,
            "replaced": True,
        }
        require_page(observed, canvas=True, device=True)
        for field in ("offscreenCanvas", "requestDevice"):
            with self.subTest(field=field), self.assertRaises(RuntimeError):
                require_page(
                    {k: v for k, v in observed.items() if k != field},
                    canvas=True,
                    device=True,
                )

    def test_combined_mode_rejects_incorrect_texture_lifetime(self):
        for retained, replaced in ((True, False), (False, True)):
            observed = canvas_result() | device_result()
            observed["requestDevice"]["currentTexture"] = {
                "retained": retained,
                "replaced": replaced,
            }
            with (
                self.subTest(retained=retained, replaced=replaced),
                self.assertRaisesRegex(RuntimeError, "current texture lifetime"),
            ):
                require_page(observed, canvas=True, device=True)

    def test_json_is_saved_and_printed_on_engine_path_failure(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "report.json"
            stdout = io.StringIO()
            with (
                contextlib.redirect_stdout(stdout),
                self.assertRaises(FileNotFoundError),
            ):
                check(root, canvas=True, output=output)
            saved = json.loads(output.read_text())
            self.assertEqual(saved, json.loads(stdout.getvalue()))
            self.assertIn("libWPEWebKit-2.0.so.1", saved["probe_error"])
