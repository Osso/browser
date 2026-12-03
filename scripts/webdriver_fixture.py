"""HTTP client for a private, loopback WebDriver fixture."""

import json
import time
from urllib.error import HTTPError, URLError
from urllib.request import ProxyHandler, Request, build_opener

OPENER = build_opener(ProxyHandler({}))


def webdriver_request(base, path, method="GET", body=None, timeout=30):
    request = Request(
        base + path,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json"},
        method=method,
    )
    try:
        response = OPENER.open(request, timeout=timeout)
    except HTTPError as error:
        response = error
    with response:
        return response.status, json.load(response)["value"]


def webdriver_ok(base, path, method="GET", body=None, timeout=30):
    status, value = webdriver_request(base, path, method, body, timeout)
    if status != 200:
        raise AssertionError(f"{method} {path}: HTTP {status}: {value}")
    return value


def wait_for_driver(base):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        try:
            if webdriver_ok(base, "/status", timeout=1)["ready"] is True:
                return
        except (URLError, ConnectionError, TimeoutError):
            pass  # The driver might not be accepting requests yet.
        time.sleep(0.1)
    raise RuntimeError("private WPEWebDriver did not become ready")
