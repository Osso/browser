# Browser for macOS

The Mac app uses AppKit and the system `WKWebView`. It does not build the Linux WPE engine.

- [x] A dark vertical tab list, address field, Back, Forward and Reload control the selected page.
- [ ] Command-T opens a tab, Command-W closes it, Command-L selects the address and Command-Q quits.
- [x] Quit saves the ordered tab URLs and selection to `~/Library/Application Support/OssoBrowser/session.json`. Restart loads the selected page first. Other tabs load when selected.
- [x] `Browser --session-file PATH` loads and saves the specified file. A missing file starts one blank tab. An unreadable session does not get overwritten.
- [ ] A save error cancels quit.

`mac/Tests/Smoke.swift` uses two launches of the app delegate and a loopback server. It calls the navigation actions, checks titles and URLs, and checks the toolbar, tab positions and WebKit pixels. [Run 52526324883](https://github.com/Osso/browser/actions/runs/52526324883) passed on Apple Silicon. `mac/Tests/SessionTests.swift` covers session files and address parsing. These tests do not send keyboard events or start the packaged executable.

On 2026-12-30, the packaged executable from [artifact 18148127199](https://github.com/Osso/browser/actions/runs/52526324883/artifacts/18148127199) ran on macOS 26.7.3 arm64. Only the selected middle tab requested its loopback page. After navigation and normal termination, the next launch requested only the updated URL. Both exits returned 0. Invalid arguments returned 1, and `--help` returned 0. The test launched the executable directly. Gatekeeper rejected the ad hoc signature. Finder launch, keyboard input, toolbar actions and screen pixels were not tested on the laptop.

Website data is temporary and shared by the open tabs. The session does not include form contents, navigation lists or credentials. The app does not read Linux profiles. It lacks tree tabs, panels, containers, Agent mode, browser-cli, extensions, downloads, JavaScript dialogs, a file picker, password integration, bookmarks and persistent visit history.

Build on macOS 13 or newer with Xcode tools: `python3 -B mac/build.py --test`. The two-job build makes `target/mac/Browser.app` and `target/mac/Browser.zip` for the build machine architecture. The app is signed ad hoc, not notarized.
