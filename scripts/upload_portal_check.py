"""Run the Rust picker test against a disposable D-Bus FileChooser, never the live portal."""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from gi.repository import Gio, GLib

NAME = "org.freedesktop.portal.Desktop"
OBJECT = "/org/freedesktop/portal/desktop"
XML = """<node><interface name="org.freedesktop.portal.FileChooser">
<property name="version" type="u" access="read"/>
<method name="OpenFile"><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
</interface></node>"""


def fixture(binary, path):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    calls = []

    def choose(connection, sender, _path, _interface, _method, params, invocation):
        _, title, options = params.unpack()
        calls.append((title, options["accept_label"], options["multiple"]))
        client = sender[1:].replace(".", "_")
        handle = f"{OBJECT}/request/{client}/{options['handle_token']}"
        invocation.return_value(GLib.Variant("(o)", (handle,)))
        denied = len(calls) > 1
        data = {} if denied else {"uris": GLib.Variant("as", [path.as_uri()])}
        connection.emit_signal(
            sender,
            handle,
            "org.freedesktop.portal.Request",
            "Response",
            GLib.Variant("(ua{sv})", (int(denied), data)),
        )

    interface = Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0]
    bus.register_object(
        OBJECT, interface, choose, lambda *_: GLib.Variant("u", 4), None
    )
    reply = bus.call_sync(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        GLib.Variant("(su)", (NAME, 4)),
        None,
        Gio.DBusCallFlags.NONE,
        2000,
        None,
    )
    assert reply.unpack() == (1,)
    env = dict(
        os.environ,
        UPLOAD_TEST_BUS=os.environ["DBUS_SESSION_BUS_ADDRESS"],
        XDG_CONFIG_HOME=str(path.parent / "config"),
    )
    with subprocess.Popen(
        [binary, "private_portal_selection", "--ignored", "--nocapture"], env=env
    ) as proc:
        loop = GLib.MainLoop()

        def finished():
            if proc.poll() is None:
                return True
            loop.quit()
            return False

        GLib.timeout_add(50, finished)
        GLib.timeout_add_seconds(15, loop.quit)
        loop.run()
        if proc.poll() is None:
            proc.kill()
        assert proc.wait() == 0
    assert calls == [
        (
            f'Share files with https://fixture.test — Pi "Fixture" ("s1") — field "{field}", target "#doc"',
            "Share",
            multiple,
        )
        for multiple, field in [(False, "file"), (True, "file (multiple)")]
    ]


if __name__ == "__main__":
    if len(sys.argv) == 2:
        subprocess.run(
            [
                "dbus-run-session",
                "--",
                sys.executable,
                __file__,
                sys.argv[1],
                "private",
            ],
            check=True,
        )
    else:
        with tempfile.TemporaryDirectory() as tmp:
            dummy = Path(tmp) / "synthetic.txt"
            dummy.write_bytes(b"abc")
            fixture(sys.argv[1], dummy)
