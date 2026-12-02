"""Check real page color-scheme media queries on a disposable Wayland seat.

Run: python scripts/color_scheme_check.py OUT [--binary target/release/browser]
Requires system Python PyGObject, gdbus, and the existing private-seat tools.
The fake Settings portal runs only on Seat's non-activating private D-Bus.
"""

import argparse
import fnmatch
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from seat import ROOT, RangeHandler, Seat, serve_fixtures

DEST = "org.freedesktop.portal.Desktop"
OBJECT = "/org/freedesktop/portal/desktop"
SETTINGS = "org.freedesktop.portal.Settings"
APPEARANCE = "org.freedesktop.appearance"
CONTROL = "org.example.ColorSchemeFixture"
KEY = "color-scheme"
SCHEMES = {"dark": 1, "light": 2}
EXPECTED = {
    "dark": {"dark": True, "light": False, "css": "rgb(21, 31, 41)"},
    "light": {"dark": False, "light": True, "css": "rgb(240, 242, 244)"},
}
XML = f"""<node>
  <interface name="{SETTINGS}">
    <property name="version" type="u" access="read"/>
    <method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="v" direction="out"/></method>
    <method name="ReadOne"><arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="v" direction="out"/></method>
    <method name="ReadAll"><arg type="as" direction="in"/>
      <arg type="a{{sa{{sv}}}}" direction="out"/></method>
    <signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
  </interface>
  <interface name="{CONTROL}">
    <method name="SetColorScheme"><arg type="u" direction="in"/></method>
  </interface>
</node>"""


def launch_with_portal(out, binary):
    """Entry point inside Cage: own the portal name before starting the browser."""
    from gi.repository import Gio, GLib

    # The wrapper is only invoked by Seat, never on the user's session bus.
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    if (
        not runtime.name.startswith("browser-seat-")
        or not (runtime / "bus.conf").is_file()
    ):
        raise RuntimeError("Settings fixture requires a private Seat")
    address = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    color = SCHEMES["dark"]

    def method(conn, sender, path, interface, name, params, invocation):
        nonlocal color
        args = params.unpack()
        with (out / "portal.log").open("a") as log:
            print(f"{sender}: {name} {args!r}; color-scheme={color}", file=log)
        value = GLib.Variant("u", color)
        if interface == CONTROL and name == "SetColorScheme":
            if args[0] not in SCHEMES.values():
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.InvalidArgs", "invalid scheme"
                )
                return
            color = args[0]
            conn.emit_signal(
                None,
                OBJECT,
                SETTINGS,
                "SettingChanged",
                GLib.Variant("(ssv)", (APPEARANCE, KEY, GLib.Variant("u", color))),
            )
            invocation.return_value(None)
        elif name == "ReadAll":
            patterns = args[0]
            matches = not patterns or any(
                not p or fnmatch.fnmatchcase(APPEARANCE, p) for p in patterns
            )
            values = {APPEARANCE: {KEY: value}} if matches else {}
            invocation.return_value(GLib.Variant("(a{sa{sv}})", (values,)))
        elif name in ("Read", "ReadOne") and args == (APPEARANCE, KEY):
            # Read is the legacy double-variant API; ReadOne has one variant.
            if name == "Read":
                value = GLib.Variant("v", value)
            invocation.return_value(GLib.Variant("(v)", (value,)))
        else:
            invocation.return_dbus_error(
                "org.freedesktop.portal.Error.NotFound", "unknown setting"
            )

    def version(*_):
        return GLib.Variant("u", 2)

    info = Gio.DBusNodeInfo.new_for_xml(XML)
    for interface in info.interfaces:
        connection.register_object(OBJECT, interface, method, version, None)
    reply = connection.call_sync(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        GLib.Variant("(su)", (DEST, 4)),
        GLib.VariantType.new("(u)"),
        Gio.DBusCallFlags.NONE,
        3000,
        None,
    )
    if reply.unpack() != (1,):
        raise RuntimeError(f"could not own Settings portal: {reply}")
    (out / "bus-address").write_text(address)
    with subprocess.Popen([str(binary)]) as browser:
        loop = GLib.MainLoop()

        def check_browser():
            if browser.poll() is None:
                return True
            loop.quit()
            return False

        GLib.timeout_add(100, check_browser)
        loop.run()
        return browser.returncode


def portal_call(address, method, *args):
    # --address is mandatory: never allow gdbus to discover a host bus.
    return subprocess.run(
        [
            "gdbus",
            "call",
            "--address",
            address,
            "--dest",
            DEST,
            "--object-path",
            OBJECT,
            "--method",
            method,
            *args,
        ],
        check=True,
        capture_output=True,
        text=True,
        timeout=5,
    ).stdout.strip()


def set_scheme(address, scheme):
    portal_call(address, CONTROL + ".SetColorScheme", str(SCHEMES[scheme]))
    readback = portal_call(address, SETTINGS + ".ReadOne", APPEARANCE, KEY)
    assert readback == f"(<uint32 {SCHEMES[scheme]}>,)", readback


class Handler(RangeHandler):
    def do_POST(self):
        if self.path != "/color-scheme-state":
            self.send_error(404)
            return
        state = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with self.server.state_lock:
            self.server.reports.setdefault(state["page"], []).append(state)
        self.send_response(204)
        self.end_headers()


def wait_for(predicate, description, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.1)
    raise AssertionError(f"timed out: {description}")


def reports(server, page):
    with server.state_lock:
        return list(server.reports.get(page, []))


def assert_document(server, page, document_id):
    assert {s["documentId"] for s in reports(server, page)} == {document_id}, (
        f"{page} reloaded"
    )


def check_initial(server, page, scheme):
    states = reports(server, page)
    return (
        states
        and states[0]["initial"] == EXPECTED[scheme]
        and states[-1]["current"] == EXPECTED[scheme]
    )


def check_live(server, document_id, scheme, changes):
    assert_document(server, "first", document_id)
    current = reports(server, "first")[-1]
    return current["current"] == EXPECTED[scheme] and current["changes"] == changes


def run_check(seat, server, out):
    # The private HOME hides user-installed PIL (a dependency of links_check).
    # Only the outer test driver needs the navigation helper.
    from links_check import navigate

    results = {}

    def stage(name, assertion):
        try:
            wait_for(assertion, name)
        except AssertionError as error:
            results[name] = str(error)
            print(f"FAIL {name}: {error}", flush=True)
        else:
            results[name] = "PASS"
            print(f"PASS {name}", flush=True)
        finally:
            seat.screenshot(name)

    seat.wait_for_window("browser")
    address = (out / "bus-address").read_text()
    # Confirm an appearance Read from the actual client before making our own
    # calls; startup failure should not be confused with a broken fake portal.
    portal_log = out / "portal.log"
    wait_for(
        lambda: (
            portal_log.exists()
            and f"Read ('{APPEARANCE}', '{KEY}'); color-scheme=1"
            in portal_log.read_text()
        ),
        "client reads initial dark portal setting",
    )
    url = f"http://127.0.0.1:{server.server_port}/color-scheme.html"
    navigate(seat, url + "?page=first")
    first = wait_for(lambda: reports(server, "first"), "first page reports DOM state")[
        0
    ]
    document_id = first["documentId"]
    stage("initial-dark", lambda: check_initial(server, "first", "dark"))

    set_scheme(address, "light")
    stage("live-light", lambda: check_live(server, document_id, "light", ["light"]))
    set_scheme(address, "dark")
    stage(
        "live-dark", lambda: check_live(server, document_id, "dark", ["light", "dark"])
    )

    seat.key("t", ("ctrl",))
    navigate(seat, url + "?page=new")
    stage("new-page-dark", lambda: check_initial(server, "new", "dark"))
    assert_document(server, "first", document_id)
    new = wait_for(lambda: reports(server, "new"), "new page reports DOM state")[0]
    assert new["documentId"] != document_id, "new page reused the original document"
    assert_document(server, "new", new["documentId"])
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    home = out / "home"
    home.mkdir()
    with serve_fixtures(handler=Handler) as server:
        server.reports = {}
        server.state_lock = threading.Lock()
        try:
            command = [
                sys.executable,
                str(Path(__file__).resolve()),
                "--portal",
                str(out),
                str(args.binary.resolve()),
            ]
            with Seat(command, out, scale=1, env={"HOME": str(home)}) as seat:
                results = run_check(seat, server, out)
            (out / "result.json").write_text(json.dumps(results, indent=2))
            return int(any(result != "PASS" for result in results.values()))
        finally:
            server.shutdown()
            (out / "dom.json").write_text(json.dumps(server.reports, indent=2))
            (out / "bus-address").unlink(missing_ok=True)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--portal":
        raise SystemExit(launch_with_portal(Path(sys.argv[2]), Path(sys.argv[3])))
    raise SystemExit(main())
