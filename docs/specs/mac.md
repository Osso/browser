# Browser for macOS

The Mac app uses AppKit and the system `WKWebView`. It does not build the Linux WPE engine.

- [x] A dark vertical tab list, address field, Back, Forward and Reload control the selected page.
- [ ] Command-T opens a tab, Command-W closes it, Command-L selects the address and Command-Q quits.
- [x] Quit saves the ordered tab URLs and selection to `~/Library/Application Support/OssoBrowser/session.json`. Restart loads the selected page first. Other tabs load when selected.
- [ ] `Browser --session-file PATH` uses only that session file. An unreadable session stops startup without replacing it. A save error cancels quit.

`mac/Tests/Smoke.swift` uses two launches of the app delegate and a loopback server. It calls the navigation actions, checks titles and URLs, and checks the toolbar, tab positions and WebKit pixels. [Run 52526324883](https://github.com/Osso/browser/actions/runs/52526324883) passed on Apple Silicon. `mac/Tests/SessionTests.swift` covers session files and address parsing. These tests do not send keyboard events or start the packaged executable.

Website data is temporary and shared by the open tabs. The session does not include form contents, navigation lists or credentials. The app does not read Linux profiles. It lacks tree tabs, panels, containers, Agent mode, browser-cli, extensions, downloads, JavaScript dialogs, a file picker, password integration, bookmarks and persistent visit history.

Build on macOS 13 or newer with Xcode tools: `python3 -B mac/build.py --test`. The two-job build makes `target/mac/Browser.app` and `target/mac/Browser.zip` for the build machine architecture. The app is signed ad hoc, not notarized.
