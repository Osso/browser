"""Read and press Browser's own controls over AT-SPI, as an accessibility client does.

Run from scripts/: python accessibility_check.py OUT --binary PATH [--flat]
`--flat` is for the Agent build, which has no panels and no page dialog.
The seat has its own D-Bus and accessibility bus; nothing reaches the desktop.
"""

import argparse
import json
import subprocess
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from seat import Seat, executable_path, seat_processes

# The app looks for the accessibility bus once, when it starts, and the seat's bus starts
# no services. dbus-broker would start them through systemd, which the seat does not have.
START = """
ATSPI_DBUS_IMPLEMENTATION=dbus-daemon /usr/lib/at-spi-bus-launcher --launch-immediately &
gdbus wait --session --timeout 10 org.a11y.Bus
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \\
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>'
exec "$0"
"""
WAIT = 15
DIALOG_SCRIPT = "<script>setTimeout(() => confirm('Synthetic question'), 500)</script>"


def client(arguments: list[str]) -> None:
    """`list` prints every element; `press` or `focus` role name acts on the topmost match."""
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    def walk(node):
        yield node
        for index in range(node.get_child_count()):
            if child := node.get_child_at_index(index):
                yield from walk(child)

    Atspi.init()
    desktop = Atspi.get_desktop(0)
    apps = [desktop.get_child_at_index(index) for index in range(desktop.get_child_count())]
    if arguments == ["pages"]:
        pages = [app for app in apps if app and app.get_toolkit_name() == "WPEPlatform"]
        print(json.dumps([app.get_child_count() for app in pages]))
        return
    # WPE puts web pages on the bus as applications of their own.
    own = [app for app in apps if app and "AccessKit" in app.get_toolkit_name()]
    if not own:
        print("applications:", [(a.get_name(), a.get_toolkit_name()) for a in apps if a], file=sys.stderr)
    if arguments == ["list"]:
        for attempt in range(5):
            try:
                print(json.dumps([describe(Atspi, node) for app in own for node in walk(app)]))
                return
            except GLib.GError as error:  # An element went away during the walk.
                print(f"list, attempt {attempt}: {error}", file=sys.stderr)
                time.sleep(0.2)
        sys.exit("the elements did not stay long enough to list them")
    nodes = [node for app in own for node in walk(app)]
    verb, role, name = arguments
    found = [node for node in nodes if (node.get_role_name(), node.get_name()) == (role, name)]
    if not found:
        sys.exit(f"no {role} {name!r}")
    target = found[-1]
    if not (target.grab_focus() if verb == "focus" else target.do_action(0)):
        sys.exit(f"{role} {name!r} refused: {verb}")


def describe(atspi, node) -> dict:
    action = node.get_action_iface()
    component = node.get_component_iface()
    box = component.get_extents(atspi.CoordType.WINDOW) if component else None
    return {
        "role": node.get_role_name(),
        "name": node.get_name() or "",
        "selected": node.get_state_set().contains(atspi.StateType.SELECTED),
        "actions": action.get_n_actions() if action else 0,
        "centre": [box.x + box.width // 2, box.y + box.height // 2] if box else None,
        "height": box.height if box else 0,
    }


class Pages(BaseHTTPRequestHandler):
    """/Name is a page titled Name; /Question also opens a confirm dialog."""

    def do_GET(self):
        name = self.path.strip("/")
        script = DIALOG_SCRIPT if name == "Question" else ""
        body = f"<!doctype html><title>{name}</title><h1>{name}</h1>{script}".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        pass


class Check:
    def __init__(self, seat: Seat, origin: str):
        self.seat = seat
        self.origin = origin
        self.titles: set[str] = set()
        self.seat.env["DBUS_SESSION_BUS_ADDRESS"] = session_bus(seat)

    def wait(self, label: str, condition):
        deadline = time.monotonic() + WAIT
        while not (value := condition()):
            if time.monotonic() > deadline:
                self.seat.screenshot("failure")
                (self.seat.out / "failure.json").write_text(json.dumps(self.elements(), indent=1))
                raise AssertionError(f"timed out: {label}")
            time.sleep(0.3)
        print(f"ok: {label}")
        return value

    def elements(self) -> list[dict]:
        return json.loads(self.seat.run(sys.executable, "-B", __file__, "client", "list"))

    def pages(self) -> list[int]:
        """How many pages each WPE application on the bus has."""
        return json.loads(self.seat.run(sys.executable, "-B", __file__, "client", "pages"))

    def find(self, role: str, name: str) -> dict | None:
        return next((e for e in self.elements() if (e["role"], e["name"]) == (role, name)), None)

    def popup_open(self) -> bool:
        return any(e["role"] == "dialog" for e in self.elements())

    def press(self, role: str, name: str) -> None:
        self.seat.run(sys.executable, "-B", __file__, "client", "press", role, name)

    def selected_tab(self) -> str | None:
        return next(
            (e["name"] for e in self.elements() if e["role"] == "page tab" and e["selected"]), None
        )

    def wait_selected(self, label: str, name: str) -> None:
        self.wait(label, lambda: self.selected_tab() == name)

    def unchanged(self, label: str, name: str) -> None:
        time.sleep(1.5)
        actual = self.selected_tab()
        if actual != name:
            raise AssertionError(f"{label}: selected tab is {actual!r}, expected {name!r}")
        print(f"ok: {label}")

    def open_page(self, name: str, new_tab: bool) -> None:
        if new_tab:
            self.press("button", "New tab")
            self.wait(f"new tab for {name}", lambda: self.selected_tab() not in {None, *self.titles})
        self.seat.navigate(f"{self.origin}/{name}")
        self.wait_selected(f"{name} is the selected tab", name)
        self.titles.add(name)


def session_bus(seat: Seat) -> str:
    """The address of the seat's own bus, from a process that runs on it."""
    prefix = b"DBUS_SESSION_BUS_ADDRESS="
    for pid in seat_processes(seat.runtime):
        for item in (Path("/proc") / str(pid) / "environ").read_bytes().split(b"\0"):
            if item.startswith(prefix):
                return item.removeprefix(prefix).decode()
    raise RuntimeError("no seat process has a session bus")


def named_controls(check: Check, view: str) -> list[dict]:
    """The view's elements that offer an action; each must have a name."""
    elements = check.elements()
    (check.seat.out / f"{view}.json").write_text(json.dumps(elements, indent=1))
    controls = [e for e in elements if e["actions"]]
    for control in controls:
        print(f"   {control['role']} | {control['name']}")
    if nameless := [e for e in controls if not e["name"]]:
        raise AssertionError(f"{view}: controls without a name: {nameless}")
    print(f"ok: {view}: {len(controls)} controls, each with a name")
    return controls


def check_first_page_closed(check: Check) -> None:
    """The first page is older than the accessibility bridge of WPE. It closes before any
    client connects, so only this order shows if WPE still offers it to the first client."""
    check.seat.navigate(f"{check.origin}/First")
    time.sleep(1)
    check.seat.key("t", ("ctrl",))
    time.sleep(1)
    check.seat.navigate(f"{check.origin}/Second")
    time.sleep(1)
    check.seat.key("Prior", ("ctrl",))
    time.sleep(0.5)
    check.seat.key("w", ("ctrl",))
    time.sleep(1)
    check.wait("the first client finds only the open page", lambda: check.pages() == [1])
    check.wait_selected("the browser still runs", "Second")


def check_main_view(check: Check) -> None:
    present = {(e["role"], e["name"]) for e in named_controls(check, "main view")}
    required = {
        ("page tab", "Alpha"),
        ("page tab", "Bravo"),
        ("button", "Close Alpha"),
        ("button", "Reload"),
        ("button", "Site information"),
        ("button", "New tab"),
    }
    if missing := required - present:
        raise AssertionError(f"missing controls: {missing}")


def check_close(check: Check, tab: str) -> None:
    """Close is not shown, because the press on Site information puts the pointer there."""
    check.press("page tab", "Alpha")
    check.wait_selected("Alpha is selected", "Alpha")
    check.press("button", "Site information")
    check.wait("Site information is open", check.popup_open)
    check.press("button", f"Close {tab}")
    check.wait("a press on Close closes the tab", lambda: not check.find("page tab", tab))
    check.wait("the same press closes Site information", lambda: not check.popup_open())
    check.unchanged("closing another tab keeps the selected one", "Alpha")


def check_hidden_close(check: Check, tab: str) -> None:
    """After a key press the hover ends, so a mouse click selects the tab under a hidden Close."""
    check.press("page tab", "Alpha")
    check.wait_selected("Alpha is selected before the click", "Alpha")
    check.seat.move(*check.find("button", f"Close {tab}")["centre"])
    time.sleep(0.5)
    check.seat.key("Escape")
    time.sleep(0.5)
    check.seat._pointer("click left")
    check.wait_selected("a click where Close is hidden selects the tab", tab)


def check_scrolled_tab(check: Check) -> None:
    """Scrolls the list until its last visible tab is cut by the edge, then presses that tab."""
    for number in range(24):
        check.seat.key("t", ("ctrl",))
        time.sleep(0.3)
        check.seat.navigate(f"{check.origin}/Row{number}")
        time.sleep(0.3)
    check.wait_selected("the list is longer than the window", "Row23")
    check.press("page tab", "Alpha")
    check.wait_selected("the pinned tab is selected", "Alpha")
    # The list ends at the New tab button below it, or at the window if the button is above.
    button = check.find("button", "New tab")
    button_top = button["centre"][1] - button["height"] // 2
    limit = button_top if button_top > check.find("page tab", "Row10")["centre"][1] else check.seat.size[1]
    x = check.find("page tab", "Row10")["centre"][0]
    check.seat.move(x, limit - 150)
    for _ in range(12):
        tabs = [e for e in check.elements() if e["role"] == "page tab" and e["name"].startswith(("Row", "Bravo"))]
        cut = [e for e in tabs if 2 - e["height"] // 2 < limit - e["centre"][1] < e["height"] // 2 - 2]
        if cut:
            break
        check.seat.scroll(-1)
        time.sleep(0.5)
    else:
        raise AssertionError(f"no tab is cut at {limit}: {tabs}")
    print(f"   cut at {limit}: {cut[0]}")
    check.press("page tab", cut[0]["name"])
    check.wait_selected("a press on a partly visible tab selects it", cut[0]["name"])


# What each opener shows that is not there before.
PANELS = {
    "History subpanel": ("button", "Clear history"),
    "Bookmarks": ("button", "Bookmarks Toolbar"),
    "Recently closed subpanel": ("button", "Reopen Question"),
    "New panel": ("radio button", "Briefcase"),
    "Settings": ("page tab", "Certificates"),
}


def check_panels(check: Check) -> None:
    for opener, content in PANELS.items():
        if check.find(*content):
            raise AssertionError(f"{content} is present before {opener} opens")
        check.press("button", opener)
        check.wait(f"{opener} opens", lambda: check.find(*content))
        named_controls(check, opener)
        if opener == "New panel":
            check.press("button", "Cancel")


def check_press_closes_history(check: Check) -> None:
    content = PANELS["History subpanel"]
    check.open_page("Delta", new_tab=True)
    check.press("button", "History subpanel")
    check.wait("the History subpanel is open", lambda: check.find(*content))
    check.press("page tab", "Alpha")
    check.wait("a press on a tab closes it", lambda: not check.find(*content))
    check.wait_selected("the same press selects the tab", "Alpha")


def check_presses(check: Check) -> None:
    check.press("page tab", "Alpha")
    check.wait_selected("a press on a tab selects it", "Alpha")
    check.press("page tab", "Bravo")
    check.wait_selected("a press on another tab selects that one", "Bravo")
    check.open_page("Charlie", new_tab=False)
    check.press("button", "Back")
    check.wait_selected("a press on Back goes back", "Bravo")


def check_behind_menu(check: Check) -> None:
    tab = check.find("page tab", "Bravo")
    check.seat.click(*tab["centre"], button="right")
    check.wait("the tab menu has named rows", lambda: menu_rows(check))
    check.press("page tab", "Alpha")
    check.unchanged("a press on a tab behind the menu does not select it", "Bravo")
    if not menu_rows(check):
        raise AssertionError("a press behind the menu closed it")
    check.seat.key("Escape")
    check.wait("Escape closes the menu", lambda: not menu_rows(check))


def menu_rows(check: Check) -> list[dict]:
    rows = [e for e in check.elements() if e["role"] == "menu item"]
    if nameless := [e for e in rows if not e["name"]]:
        raise AssertionError(f"menu rows without a name: {nameless}")
    return rows


def check_site_information(check: Check) -> None:
    check.press("button", "Site information")
    check.wait("a press on Site information opens it", check.popup_open)
    check.seat.key("Escape")
    check.wait("Escape closes it", lambda: not check.popup_open())
    check.seat.run(sys.executable, "-B", __file__, "client", "focus", "button", "Site information")
    check.seat.key("Return")
    check.wait("Enter on the focused button opens it", check.popup_open)
    check.seat.key("Escape")
    check.wait("Escape closes it again", lambda: not check.popup_open())


def choose(check: Check, tab: str, role: str, name: str) -> None:
    """Opens the tab's menu with the mouse, then presses one of its rows or icon buttons."""
    check.seat.click(*check.find("page tab", tab)["centre"], button="right")
    check.wait(f"the menu of {tab} has {name}", lambda: check.find(role, name))
    check.press(role, name)
    check.wait("the menu closes", lambda: not menu_rows(check))


def check_pinned_tab(check: Check) -> None:
    """A pinned tile is so small that its audio button covers its centre."""
    choose(check, "Alpha", "menu item", "Pin")
    choose(check, "Alpha", "button", "Mute")
    check.wait("the pinned tab has a named audio button", lambda: check.find("button", "Unmute Alpha"))
    check.press("page tab", "Bravo")
    check.wait_selected("another tab is selected", "Bravo")
    check.press("page tab", "Alpha")
    check.wait_selected("a press on the pinned tab selects it", "Alpha")
    if not check.find("button", "Unmute Alpha"):
        raise AssertionError("a press on the pinned tab changed its audio")
    check.press("button", "Unmute Alpha")
    check.wait("a press on its audio button unmutes it", lambda: not check.find("button", "Unmute Alpha"))
    check.press("page tab", "Bravo")
    check.wait_selected("Bravo is selected again", "Bravo")


def check_behind_dialog(check: Check) -> None:
    check.open_page("Question", new_tab=False)
    check.wait("the page dialog is open", lambda: check.find("button", "OK"))
    check.press("page tab", "Alpha")
    check.unchanged("a press on a tab behind the dialog has no effect", "Question")
    check.press("button", "Back")
    check.unchanged("a press on Back behind the dialog has no effect", "Question")
    if not check.find("button", "OK"):
        raise AssertionError("a press behind the dialog closed it")
    check.press("button", "OK")
    check.wait("a press on OK closes the dialog", lambda: not check.find("button", "OK"))
    check.unchanged("the earlier press on Back does not follow later", "Question")
    check.press("page tab", "Alpha")
    check.wait_selected("the same press works after the dialog is closed", "Alpha")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=executable_path, required=True)
    parser.add_argument("--flat", action="store_true", help="the Agent build")
    options = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Pages) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with Seat(["sh", "-ec", START, str(options.binary)], options.out, scale=1) as seat:
                seat.wait_for_window("browser-agent" if options.flat else "browser")
                check = Check(seat, f"http://127.0.0.1:{server.server_port}")
                check_first_page_closed(check)
                check.wait("the window is on the accessibility bus", lambda: check.selected_tab())
                check.open_page("Alpha", new_tab=False)
                check.open_page("Bravo", new_tab=True)
                check_main_view(check)
                check_presses(check)
                check_site_information(check)
                check_behind_menu(check)
                check_pinned_tab(check)
                if not options.flat:
                    check_behind_dialog(check)
                hidden = "Bravo" if options.flat else "Question"
                check_hidden_close(check, hidden)
                check_close(check, hidden)
                if not options.flat:
                    check_press_closes_history(check)
                    check_panels(check)
                check_scrolled_tab(check)
        finally:
            server.shutdown()
    print("PASS")


if __name__ == "__main__":
    if sys.argv[1:2] == ["client"]:
        client(sys.argv[2:])
    else:
        main()
