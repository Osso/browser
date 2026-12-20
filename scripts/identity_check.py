"""Check the desktop identity and profile directory of full, automation and agent windows.

Usage: python scripts/identity_check.py OUT_DIR [--full PATH] [--agent PATH]

The agent binary is the `--no-default-features` build. For RM artifacts, pass
`--full target/rm/browser-desktop-<full HEAD>/bin/browser` and
`--agent target/rm/browser-agent-<full HEAD>/bin/browser` with the full commit ID.
The default paths are for local Cargo builds.
"""

import argparse
import configparser
import json
import re
import time
from pathlib import Path

from seat import ROOT, Seat

COLOR = re.compile(r"#[0-9a-fA-F]{3,8}\b")


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def check_assets(app_id, icon):
    """The desktop entry named after the app ID points at that app's own icon."""
    desktop = configparser.ConfigParser(interpolation=None)
    desktop.read(ROOT / f"assets/{app_id}.desktop")
    entry = desktop["Desktop Entry"]
    require(entry["Icon"] == icon, f"{app_id}.desktop icon: {entry['Icon']!r}")
    require(entry["StartupWMClass"] == app_id, f"{app_id}.desktop StartupWMClass")
    return (ROOT / f"assets/{app_id}.svg").read_text()


def check_recolored_icon():
    full = check_assets("browser", "browser-frost")
    agent = check_assets("browser-agent", "browser-agent")
    require(COLOR.sub("#", full) == COLOR.sub("#", agent), "agent icon shape differs")
    palette = {"#e7f4ff": "#fff0cc", "#187af9": "#ce7000", "#102b52": "#512b07"}
    require(set(COLOR.findall(full)) == set(palette), "unexpected Frost colours")
    require(
        COLOR.sub(lambda match: palette[match.group()], full) == agent,
        "agent icon is not the amber Frost recolour",
    )


def check_window(binary, args, app_id, out):
    with Seat([str(binary), *args], out, scale=1) as seat:
        seat.wait_for_window(app_id)
        windows = json.loads(seat.run("niri", "msg", "--json", "windows"))
        ids = sorted({window["app_id"] for window in windows})
        require(ids == [app_id], f"{binary} {args}: window app IDs {ids}")
        if args:
            return
        # The profile directory is named after the app ID; the other profile stays absent.
        other = "browser" if app_id == "browser-agent" else "browser-agent"
        deadline = time.monotonic() + 10
        while not (out / f"data/{app_id}/session.sqlite").exists():
            require(time.monotonic() < deadline, f"no {app_id} session database")
            time.sleep(0.2)
        for root in ("config", "data", "cache"):
            require(not (out / root / other).exists(), f"{app_id} wrote {root}/{other}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--full", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument(
        "--agent", type=Path, default=ROOT / "target/agent/release/browser"
    )
    args = parser.parse_args()
    out = args.out.resolve()
    check_recolored_icon()
    print("PASS agent icon is a recoloured copy with its own desktop entry")
    for name, binary, flags, app_id in [
        ("full", args.full, [], "browser"),
        ("automation", args.full, ["--automation"], "browser"),
        ("agent", args.agent, [], "browser-agent"),
    ]:
        check_window(binary, flags, app_id, out / name)
        print(f"PASS {name} window app_id {app_id}")


if __name__ == "__main__":
    main()
