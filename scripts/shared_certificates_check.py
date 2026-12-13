"""Exercise shared TLS approvals and their admin page using disposable profiles and localhost."""

import argparse
import json
import tempfile
from contextlib import contextmanager
from pathlib import Path

from layout import PAGE_X, PAGE_Y, ROOT
from private_windows_check import window_id
from seat import Seat
from site_connection_check import SiteCheck, make_certificate, serve_page
from tab_menu_check import Probe, text_positions


@contextmanager
def start(binary, out, profile):
    env = {
        f"XDG_{name}_HOME": str(profile / name.lower())
        for name in ("DATA", "CONFIG", "CACHE", "STATE")
    }
    env.update(HOME=str(profile), RUST_LOG="browser=debug,warn")
    with Seat([str(binary)], out, scale=1.0, env=env) as seat:
        seat.wait_for_window("browser")
        check = SiteCheck(seat, "")
        check.label = out.name
        yield check


def prepare(profile, active_url=""):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(
        '[[container]]\nid="work"\nname="Work"\ncolor="orange"\nicon="briefcase"\nuser_agent="WorkTLSFixture"\n'
    )
    root = profile / "data/browser"
    root.mkdir(parents=True)
    tabs = [
        {"id": i, "panel": "tabs", "container": container, "title": title, "url": ""}
        for i, container, title in [(1, "work", "Work"), (2, None, "Normal")]
    ]
    tabs[0]["url"] = active_url
    (root / "session.json").write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_panel": "tabs",
                        "active_tab": 1,
                        "panels": [{"id": "tabs", "active_tab": 1}],
                        "tabs": tabs,
                    }
                ]
            }
        )
    )
    return root


def page_text(check, label):
    probe = Probe(check.seat, None)
    return probe.wait(
        "admin-" + label.replace(" ", "-"),
        lambda shot: next(
            iter(
                text_positions(
                    shot, label, (PAGE_X, PAGE_Y, 1280 - PAGE_X, 790 - PAGE_Y)
                )
            ),
            None,
        ),
    )


def remove_grant(check):
    check.navigate("about:certificates")
    page_text(check, "localhost")
    for label in ("Remove", "Cancel", "Remove", "Confirm remove"):
        check.seat.click(*page_text(check, label))


def run(out, binary):
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        directory = Path(tmp)
        make_certificate(directory)
        profile = out / "profile"
        prepare(profile)
        agents = []
        with serve_page(directory, cert="trust-first", request_agents=agents) as (
            port,
            received,
            _,
        ):
            url = f"https://localhost:{port}/rejected"
            with start(binary, out / "01-share", profile) as check:
                check.approve_certificate(url, received)
                assert agents[-1] == "WorkTLSFixture", agents
                check.navigate("about:certs")
                page_text(check, "localhost")
                received.clear()
                check.seat.key("2", ("ctrl",))
                check.navigate_to(url, "tls ready")
                assert received.is_set() and agents[-1] != "WorkTLSFixture", agents
                received.clear()
                check.seat.key("p", ("ctrl", "shift"))
                window_id(check, "New Tab", private=True)
                check.navigate(url)
                private_accepted = received.wait(3)
                if not private_accepted:
                    page_text(check, "This connection is not private")
                check.navigate("about:certs")
                page_text(check, "normal browser window")
            # Recreate the previous on-disk format in a fresh profile. Start the
            # shared store from nothing; the admin entry must come from migration.
            migrated = out / "legacy-profile"
            legacy_root = prepare(migrated)
            old = legacy_root / "containers/work/certificate-exceptions"
            old.mkdir(parents=True)
            (old / "fixture.json").write_text(
                json.dumps(
                    {
                        "host": "localhost",
                        "leaf_pem": (directory / "trust-first.pem").read_text(),
                    }
                )
            )
            with start(binary, out / "02-migrate-remove", migrated) as check:
                check.seat.key("2", ("ctrl",))
                check.navigate_to(url, "tls ready")
                assert received.is_set() and agents[-1] != "WorkTLSFixture", agents
                remove_grant(check)
                page_text(check, "No saved site certificate exceptions.")
            received.clear()
            with start(binary, out / "03-restart", migrated) as check:
                check.navigate(url)
                check.tls_error_page(url)
                assert not received.is_set(), "removed approval survived restart"
            print(
                "PASS normal sharing, legacy migration, admin cancel/remove and restart rejection",
                flush=True,
            )
            assert not private_accepted, "private session inherited approval"
        print(
            "PASS named → default immediate sharing, private rejection, legacy migration, admin cancel/remove and rejection after restart"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    args = parser.parse_args()
    run(args.out.resolve(), args.binary.resolve())
