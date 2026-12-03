import contextlib
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from probe_adapter import check, require_page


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
        "requestDevice": {"outcome": "rejected", "name": "OperationError"},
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

    def test_only_operation_error_rejection_is_accepted(self):
        for device in (
            {"outcome": "resolved"},
            {"outcome": "timeout"},
            {"outcome": "threw", "name": "OperationError"},
            {"outcome": "rejected", "name": "InvalidStateError"},
        ):
            with self.subTest(device=device):
                result = canvas_result()
                result["requestDevice"] = device
                with self.assertRaises(RuntimeError):
                    require_page(result, canvas=True)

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
