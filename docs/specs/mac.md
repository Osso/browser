# Browser for macOS

The Mac app uses AppKit and the system `WKWebView`. It does not build the Linux WPE engine.

- [ ] A dark vertical tab list, address field, Back, Forward and Reload control the selected page.
- [ ] Command-T opens a tab, Command-W closes it, Command-L selects the address and Command-Q quits.
- [ ] Quit saves the ordered tab URLs and selection to `~/Library/Application Support/OssoBrowser/session.json`. Restart loads the selected page first. Other tabs load when selected.
- [ ] `Browser --session-file PATH` uses only that session file. An unreadable session stops startup without replacing it. A save error cancels quit.

Website data is temporary and shared by the open tabs. The session does not include form contents, navigation lists or credentials. The app does not read Linux profiles. It lacks tree tabs, panels, containers, Agent mode, browser-cli, extensions, downloads, password integration, bookmarks and persistent visit history.

Build on macOS 13 or newer with Xcode tools: `python3 -B mac/build.py --test`. The two-job build makes `target/mac/Browser.app` and `target/mac/Browser.zip` for the build machine architecture. The app is signed ad hoc, not notarized.
