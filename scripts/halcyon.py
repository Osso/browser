"""Start a browser binary with a chosen Halcyon engine image."""

import argparse
from pathlib import Path

ENGINE_PREFIX = Path.home() / ".local/libexec/browser/halcyon"
ENGINE_ENV = {"LD_LIBRARY_PATH": str(ENGINE_PREFIX / "lib")}


def add_engine_option(parser: argparse.ArgumentParser):
    parser.add_argument(
        "--engine",
        type=Path,
        help=f"engine image to show to the browser at {ENGINE_PREFIX}",
    )


def engine_command(binary: str, engine: Path | None) -> list[str]:
    """The engine finds its processes at its prefix, so an image is bound there."""
    if engine is None:
        return [binary]
    bind = ["--dev-bind", "/", "/", "--bind", str(engine.resolve()), str(ENGINE_PREFIX)]
    return ["bwrap", *bind, "--", binary]
