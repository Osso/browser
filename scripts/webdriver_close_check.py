"""Run: python scripts/webdriver_close_check.py (release browser, debug vpointer)."""

from contextlib import contextmanager
from pathlib import Path
import socket
from tempfile import TemporaryDirectory
import time
import unittest

from layout import MARGIN, STYLE, tab_row
from seat import ROOT, Seat, serve_fixtures
from webdriver_fixture import wait_for_driver, webdriver_request
from session_store import read_session

BROWSER = ROOT / "target/release/browser"
DRIVER = Path("/usr/bin/WPEWebDriver")


class WebDriverCloseTest(unittest.TestCase):
    @contextmanager
    def browser_session(self):
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        base = f"http://127.0.0.1:{port}"

        def request(path, method="GET", body=None):
            status, value = webdriver_request(base, path, method, body)
            self.assertEqual(status, 200, (method, path, value))
            return value

        with (
            TemporaryDirectory(dir=ROOT / "target") as out,
            TemporaryDirectory(prefix="webdriver-close-", dir="/tmp") as profile_root,
            Seat(
                [str(DRIVER), "--host=127.0.0.1", f"--port={port}"],
                Path(out),
                env={"TMPDIR": profile_root},
                scale=1,
            ) as seat,
        ):
            wait_for_driver(base)
            caps = {
                "browserName": "Browser",
                "wpe:browserOptions": {
                    "binary": str(BROWSER),
                    "args": ["--automation"],
                },
            }
            session = (
                "/session/"
                + request("/session", "POST", {"capabilities": {"alwaysMatch": caps}})[
                    "sessionId"
                ]
            )
            seat.wait_for_window("browser")
            yield base, request, session, seat, Path(profile_root)

    def assert_session_deleted(self, base, session):
        status, error = webdriver_request(base, session + "/window/handles")
        self.assertEqual((status, error["error"]), (404, "invalid session id"))

    def test_multi_view_teardown(self):
        with self.browser_session() as (base, request, session, _, _):
            handles = request(session + "/window/handles")
            self.assertEqual(len(handles), 1)
            for _ in range(8):
                handle = request(session + "/window/new", "POST", {"type": "tab"})[
                    "handle"
                ]
                self.assertNotIn(handle, handles)
                handles.append(handle)
            for _ in range(5):
                request(session + "/window", "POST", {"handle": handles.pop()})
                self.assertCountEqual(request(session + "/window", "DELETE"), handles)
            self.assertIsNone(request(session, "DELETE"))
            self.assert_session_deleted(base, session)

    def wait_for_tabs(self, profile_root, predicate, message):
        deadline = time.monotonic() + 10
        tabs = []
        while time.monotonic() < deadline:
            paths = list(
                profile_root.glob(
                    "browser-automation-*/XDG_DATA_HOME/browser/session.sqlite"
                )
            )
            if paths:
                self.assertEqual(len(paths), 1)
                tabs = read_session(paths[0])["windows"][0]["tabs"]
                if predicate(tabs):
                    return tabs
            time.sleep(0.1)
        self.fail(f"{message}: {tabs}")

    def open_child(self, request, session, parent, handles, url):
        request(session + "/window", "POST", {"handle": parent})
        element = request(
            session + "/element",
            "POST",
            {
                "using": "css selector",
                "value": "#target",
            },
        )["element-6066-11e4-a52e-4f735466cecf"]
        request(f"{session}/element/{element}/click", "POST", {})
        deadline = time.monotonic() + 10
        actual = request(session + "/window/handles")
        while len(actual) == len(handles) and time.monotonic() < deadline:
            time.sleep(0.1)
            actual = request(session + "/window/handles")
        new_handles = set(actual) - set(handles)
        self.assertEqual(len(new_handles), 1, actual)
        child = new_handles.pop()
        self.assertCountEqual(actual, [*handles, child])
        request(session + "/window", "POST", {"handle": child})
        request(session + "/url", "POST", {"url": url})
        return child

    def test_close_folded_parent_and_last_controlled_view(self):
        with (
            serve_fixtures() as server,
            self.browser_session() as (base, request, session, seat, profile_root),
        ):
            origin = f"http://127.0.0.1:{server.server_port}"
            parent_url = origin + "/links.html"
            child_urls = [
                origin + "/sidebar-birch.html",
                origin + "/sidebar-cedar.html",
            ]
            handles = request(session + "/window/handles")
            self.assertEqual(len(handles), 1)
            parent = handles[0]
            request(session + "/url", "POST", {"url": parent_url})
            for index, url in enumerate(child_urls):
                expected_urls = {parent_url, *child_urls[:index]}
                tabs = self.wait_for_tabs(
                    profile_root,
                    lambda tabs: expected_urls.issubset({tab["url"] for tab in tabs}),
                    "parent or previously opened child did not reach the tab tree",
                )
                parent_row = next(
                    i for i, tab in enumerate(tabs) if tab["url"] == parent_url
                )
                # A WebDriver context switch does not select the browser sidebar tab.
                seat.click(*tab_row(parent_row))
                handles.append(self.open_child(request, session, parent, handles, url))

            def is_parent_with_children(tabs, *, folded):
                by_url = {tab["url"]: tab for tab in tabs}
                root = by_url.get(parent_url)
                return (
                    root
                    and root["folded"] == folded
                    and all(
                        url in by_url and by_url[url]["parent"] == root["id"]
                        for url in child_urls
                    )
                )

            request(session + "/window", "POST", {"handle": parent})
            tabs = self.wait_for_tabs(
                profile_root,
                lambda tabs: is_parent_with_children(tabs, folded=False),
                "controlled parent did not acquire both child tabs",
            )
            # The ordinary defaults close folded branches and warn about hidden
            # descendants. Fold the real tree before closing via WebDriver.
            index = next(i for i, tab in enumerate(tabs) if tab["url"] == parent_url)
            by_id = {tab["id"]: tab for tab in tabs}
            depth = 0
            ancestor = tabs[index]["parent"]
            while ancestor is not None:
                depth += 1
                ancestor = by_id[ancestor]["parent"]
            x = (
                MARGIN
                + depth * STYLE["INDENT"]
                + STYLE["TAB_PADDING"]
                + STYLE["FAV_MARGIN"]
                + STYLE["FAVICON"] // 2
            )
            seat.click(x, tab_row(index)[1])
            self.wait_for_tabs(
                profile_root,
                lambda tabs: is_parent_with_children(tabs, folded=True),
                "controlled parent was not folded",
            )

            remaining_ids = {tab["id"] for tab in tabs if tab["url"] != parent_url}
            handles.remove(parent)
            self.assertCountEqual(request(session + "/window", "DELETE"), handles)
            self.wait_for_tabs(
                profile_root,
                lambda tabs: (
                    {tab["id"] for tab in tabs} == remaining_ids
                    and set(child_urls).issubset({tab["url"] for tab in tabs})
                ),
                "closing the controlled parent changed tabs other than that parent",
            )
            self.assertCountEqual(request(session + "/window/handles"), handles)
            while handles:
                request(session + "/window", "POST", {"handle": handles.pop()})
                self.assertCountEqual(request(session + "/window", "DELETE"), handles)
            self.assert_session_deleted(base, session)


if __name__ == "__main__":
    unittest.main()
