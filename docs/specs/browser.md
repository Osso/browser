# Browser

A Linux desktop web browser with tab panels, tree tabs, isolated containers, browsing history and
an address bar. This spec covers only the Linux browser; the separate macOS app has [its own spec](mac.md). The GPUI window (`gpui-kit` with the `gpui-fast` backend) hosts
WPE WebKit pages on native Wayland surfaces without copying frames. Source:
`src/`. See the [engine wiki](../wiki/systems/engine.md) for the architecture
and [Enpass passkey sign-in](enpass.md) for the website sign-in contract.
[Sidebery parity](../sidebery-parity.md) records the status of every Sidebery feature.

## Builds

- [x] `cargo build` makes the full browser. The Cargo features `bookmarks`, `containers`, `history` and `panels` are on by default.
- [x] `cargo build --no-default-features` makes the **agent build** for browser-cli agents. It has one flat tab list and no bookmark store, persistent visit history, named containers or tab panel controls. On restore, tabs from different panels and branches retain their order in the single list. The CLI can target all regular tabs but no private tabs.
  - [x] Normal tabs use the shared WebKit session. Private windows use separate sessions. The agent build omits site routing, container preferences and the container backup category. It does not create `containers.toml`, `bookmarks.json` or `history.jsonl`.
  - [x] Back and Forward work in memory. The tab session saves the current URL, not the navigation list. The agent build omits history search, suggestions, shortcuts and preferences.
- [x] The `--no-default-features` build uses the app ID and profile directory `browser-agent` for config, data and cache, and puts its shared-tab socket under `$XDG_RUNTIME_DIR/browser-agent/`. It does not use the full `browser` profile. Full and `--automation` windows keep the app ID `browser`.
- [x] The full browser uses the `browser-frost` icon name so themes do not substitute their generic `browser` icon. Agent Browser uses `browser-agent`, an amber version of the same Frost design.
- The deployed Agent unit, its working directory, the TLS mount and the desktop launcher must not depend on the checkout. The unit runs in headless Cage without VNC and supports `browser-cli --browser agent`, including `screenshot`.
- [x] Both builds handle `SIGTERM` like Quit, save all restorable windows (`scripts/session_check.py --case terminate`) and exit 0. This holds when systemd signals the whole unit, including the Agent's compositor (`scripts/terminate_check.py`, with `--profile browser` for desktop).
- [ ] The desktop link, process and shared-tab listeners wait for a connection or shutdown. None wakes on an idle timer.
- [ ] Run `browser --processes` without other arguments as the same OS user as the running desktop Browser. This read-only command does not open a window or wake tabs. The standalone agent and automation instances do not serve it. See [process diagnostics](../wiki/systems/engine.md#desktop-process-diagnostics).
  - [ ] Standard output contains a JSON array of objects with a `pid` (the live WPE main-frame host PID) and `tabs` (the tabs that share that PID). Tabs without a live main-frame process are not included. If no tabs have a live process, the array is empty.
  - [ ] Each tab has an `id`, `kind` (`user`, `agent` or `private`), `owner_session` and `hostname`. The hostname is only from HTTP(S) URLs. Missing values are `null`. Private tabs always have `null` for both `owner_session` and `hostname`. The output does not include titles, paths or ports.
  - [ ] The command exits with an error if it cannot connect to the running desktop, the WPE runtime lacks `web-process-pid`, or the request does not complete within four seconds. The endpoint is separate from signed tab control.
- [ ] On shutdown, each idle listener stops and removes the socket path it owns without waiting for a client to connect (`src/shared_tab.rs`: `dropping_an_idle_listener_wakes_it_without_a_client`). The test covers the common listener, not full Browser shutdown or timer wakeups.
- [x] If the display connection fails, both builds get up to five seconds to save all restorable windows, then exit with status 1, without a crash. This status also applies if the failure is visible before a `SIGTERM` quit ends (`scripts/presenter_failure_check.py`, with `--profile browser-agent` for the Agent).

Acceptance for `fa33284` (2026-12-11): the full and agent builds passed. On `agent-server`, systemd showed `browser-agent.service` active and enabled, with Cage set to use its headless backend. The old `browser-chromium.service`, `browser-vnc.service` and `browser-xvfb.service` units were disabled. `~/.config/environment.d/70-browser-cli.conf` sets `BROWSER_CLI_BROWSER=agent`; `~/.bashrc` sources the file and exports the variable. `target/agent-unit-acceptance/check.log` records a pass against the deployed unit with synthetic pages: two targetable tabs, selector wait, click, Back and Forward, reload, JPEG pixel checks and the agent profile.

[`scripts/build_comparison.py`](../../scripts/build_comparison.py) measures time to first visible frame, idle memory and idle CPU for both builds on fresh blank tabs in private Cage sessions.

## RM deployment

- [ ] Release Manager (RM) is the only deployment path. The deployment script must not use the legacy broker, install locally, or restart local services.
- [ ] `./deploy.sh build <variant>` requires a clean checkout, uses locked dependencies, and creates a clean artifact directory at `target/rm/browser-<variant>-<full HEAD>`. The variant is `desktop` or `agent`. Both include `bin/browser`, `bin/browser-security-key` and `browser-tls/libgiognutls.so`. `agent` uses `--no-default-features` and contains only those three files. `desktop` adds the three WPE subprocesses, two libraries, injected bundle and inspector resource from the [Halcyon image](../../prototypes/wpe-webgpu/README.md#build-the-halcyon-image-for-rm), for ten files total.
- [ ] `./deploy.sh stage <variant>` takes the manifest from the `HEAD` tree, publishes the matching build, and stages the returned digest in RM. It does not activate the release.
- [x] `./deploy.sh deploy <variant>` does the steps of `stage` and `activate` in one run and stops at the first failure (`test_deploy.py`).
- [x] A build uses the TLS module of the last build again while its source, patch, libraries and compiler are the same (`test_build_browser_tls.py`).
- [ ] `./deploy.sh activate <variant> DIGEST` and `./deploy.sh rollback <variant> DIGEST` request the named action in RM, then automatically verify its result with RM status. `./deploy.sh status <variant>` reports RM status without changing the release.
- [ ] Submit each signed operation once. The publish client prints only the digest. For operations that return a job, print only the terminal job JSON to stdout, with no queued job ID line. If polling fails, include the job ID in the error text on stderr.

## Desktop login

- Desktop Settings shows **Open Browser at login**. The checkbox reflects the desktop login configuration, not a profile preference. Changing it affects the next login without starting or stopping Browser. Report failures in Settings.
- If the `browser-gpui-try.service` user unit exists, as on `aso`, use its `graphical-session.target` enablement. Do not create a second launcher. Without the unit, use `autostart/browser.desktop` under the absolute `$XDG_CONFIG_HOME`, or under `~/.config` if the variable is unset or is not an absolute path. The entry launches the stable `~/.local/libexec/browser/bin/browser` executable. The standalone agent has no login control.

## Desktop web links

- The full browser handles HTTP and HTTPS links from desktop applications. Each link opens in a selected ordinary tab, not in a private window or the Agent panel. A running browser receives the link without reopening its profile. A cold launch restores the session before opening the link.
- The `browser.desktop` entry accepts one URL and serves as the ordinary HTTP and HTTPS desktop link handler on `aso`. The `browser-cli` default on `aso` is `browser`, which targets only the full browser's Agent panel and does not set the desktop link handler. Automation and the standalone agent do not receive desktop links.
- Regression check: [`scripts/desktop_links_check.py`](../../scripts/desktop_links_check.py) covers warm and cold desktop link handling.

## Automation

### WebDriver

Start `WPEWebDriver --host=127.0.0.1 --port=4444` on the intended display. Set `BROWSER_CLI_WPE_BINARY` to this browser's absolute release path. Use `browser-cli --browser wpe --port 4444 --session <name> open <url>`. Commands in that named session control a separate browser profile, not the daily browser. The first session request on a cold profile must succeed without a retry, with the same content filters as later requests. `scripts/wpe_cli_check.py` runs `/usr/local/bin/browser-cli` directly on a private seat to check: open, wait, URL, title, interactive snapshot, fill, click, read text, and close. The test checks the running browser's executable. The WPE snapshot lists DOM controls; it is not the Chromium accessibility tree. The automation target does not control Enpass or approve credentials.

A WebDriver close command or a JavaScript `window.close()` on a WebDriver-controlled view must close only that view immediately, independent of the tab-tree close policy. The browser must not wait for a tab-tree prompt or close the view's children. Other views keep their ordinary close policy. `python scripts/webdriver_close_check.py` checks the returned handles and session teardown.

**Known gap on stock WPE 2.54.3:** In the release-browser check, closing the folded parent preserved both children. Closing a child opened by the page with `target="_blank"` left that child's handle in the close response and in a later handle query. The same child-close check passed in the installed WPE MiniBrowser. The regression test still requires the child handle to disappear; successful closure of driver-created views does not cover this case.

### Shared browser

An ordinary browser launch accepts `browser-cli` commands on a same-user Unix socket. No browser startup option is required. In the full build, the socket reaches only tabs in the **Agent panel**. In the flat agent build, it reaches regular tabs. Neither build lists or accepts private tabs. Native Enpass prompts are not tab targets. WebDriver automation does not start this socket. Use `browser-cli tabs list` (default `--browser browser`) to obtain current target IDs, including unloaded Agent tabs. `tabs new [URL]` opens a background tab at the end of the Agent panel and returns its row (`id`, `title`, `url`, `loaded`, `instance`). `--tab ID` addresses a listed tab. Page requests also include `screenshot` (base64 PNG of the visible viewport at full size), `back`, `forward`, `reload` and `count` (matches of a CSS selector, used by `wait <selector>`). `--session KEY tabs switch INDEX` binds the session to the listed tab at the zero-based index without bringing it to the foreground. A CLI selection is not the browser window’s selection.

- [x] Every full-browser profile has one Agent panel (robot icon, orange). Layouts saved before it existed get it at startup. Its tabs use the permanent `agent` container: site rules never move them to another container, and the container cannot be removed. The panel can be renamed and hidden, but not removed or converted to bookmarks. Another tab panel always remains, so ordinary tabs never fall back into it (`panel_layout.rs`, `containers.rs`, `shared_tab_check.py`).
- [x] The nav, the hidden-panel picker, panel numbers and panel cycling omit the Agent panel while it is empty. It appears when an agent opens a tab (`panel_nav/plan.rs`, `panels_check.py`).
- [x] The Pi session that opens a tab with `new` owns it. A tab that a page opens in the Agent panel takes the owner of its opener. If a setting places it in another panel, it is an ordinary tab without an owner. Another session does not see an owned tab in `list`, and each command on it returns `unknown tab`. The owner is saved with the tab and stays the same after a restart. Local sub-agents sign as their main session, so they share its tabs; a sub-agent on another host is a separate session and opens its own tabs (`tab_owner_check.py`).
- [x] A tab without an owner is open to every session: a tab that the user moved to the Agent panel or reopened after closing, the blank first tab of the agent build, and a tab saved by a release that did not record owners.
- [x] Agent tabs keep their current URL in the saved session, but not their Back and Forward lists. These lists work only in memory. Agent visits do not enter browsing history (`browser.rs` `write_history`, `shared_tab_check.py`).

`eval SCRIPT` evaluates JavaScript on the selected Agent tab in a separate WebKit world. It shares the DOM, but not page-script globals. Do not rely on `window` properties between calls. The command serializes the immediate result as JSON without waiting for a Promise. For example, `Promise.resolve(5)` prints `{}`. A synchronous script error fails the command. `scripts/shared_tab_check.py` checks title, child count, resource timing and native status availability, and refusal of ordinary tabs. The Halcyon build of WPE WebKit 2.54.3 does not expose `PerformanceResourceTiming.responseStatus`. An undefined status in a JSON array appears as `null`. The shared-tab `failed_requests` command uses native resource events, not this JavaScript property.

The [browser-cli commands](../../../../cli/browser-cli/src/commands.rs) and [tab-selection tests](../../../../cli/browser-cli/src/tab_target.rs) define command behavior. `scripts/shared_tab_check.py` checks the installed CLI against this browser; it is not evidence for untested commands.

## What it must do

### Shared-tab snapshots and targets

- [ ] Advertise `snapshot_refs` in `capabilities`. `snapshot --interactive --compact` lists visible interactive controls with `@` references, roles, labels, states and context. It is not a full accessibility tree. Do not include editable values or selected option text in labels or context. Report a select control’s selected option text separately in `selected`.
- [ ] Without a scope, use the top document as the root. With a scope, require the CSS selector, `@` reference or role target to identify exactly one element. Include that element if it qualifies as a control. Snapshots and target lookup traverse open shadow roots and same-origin frames. They do not traverse closed shadow roots or cross-origin frames.
- [ ] Each `@` reference identifies one DOM node in its document. Reordering the same node keeps its reference. A reference is stale when the node is detached or its document is replaced, including on frame navigation. Do not resolve a stale reference to a replacement node.
- [ ] `role=button[name=Save]` matches the role and the entire snapshot label, not a substring. Match without regard to case. For the name, trim leading and trailing whitespace and collapse internal whitespace before comparison. `role=button` does not filter by name.
- [ ] A diff requires a previous snapshot of the same root in the same document. Root identity depends on the resolved node, not the text of the scope. Without that baseline, fail instead of returning a full snapshot. Mark added, changed and removed rows with `+`, `~` and `-`, respectively. Omit unchanged rows. `"baseline": false` in the argument leaves that baseline as it is (`shared_controls.test.js`).
- [x] `fill` and `type` fail with `the page restored the old value` if the page puts the old value back during its input event. A value that the page formats is accepted (`shared_page.test.js`).
- [x] A checkbox that is neither on nor off has `checked: "mixed"` (`shared_controls.test.js`).

`assets/shared_controls.test.js` covers label and context redaction, selected option text, detached references, role lookup, open shadow roots, same-origin frames and diffs against an existing baseline.

### Shared-tab waits and actions

- [ ] List `wait_state` in `capabilities`. Take one sample per `wait_state` socket request. The `argument` is a string containing a JSON object with exactly two string fields: `kind` and `target`. Accept `attached`, `visible`, `ready`, `text` and `url` with a nonblank target, and `load` with `interactive` or `complete` only. Return `"true"` or `"false"` as text on success.
- [ ] For `attached` and `visible`, check for at least one connected or visible CSS match, respectively. For `text` and `url`, find a case-sensitive substring in the body’s `innerText` or the document’s full URL, respectively. For `load`, `interactive` accepts either `interactive` or `complete`; `complete` accepts only `complete`. An invalid CSS selector is an error when evaluated, including for `ready`.
- [ ] Let `wait_state` and `count` read the committed HTTP(S) document without waiting for its load to finish. If there is no committed document ID or the view has no HTTP(S) origin, return `"false"` for `wait_state` and `"0"` for `count`.
- [ ] For `ready`, `click`, `select`, `check`, `uncheck` and `hover`, require exactly one visible, enabled match. Scroll it into view, then check that the same element still matches, its rectangle is unchanged after the 50 ms wait, and the top hit at its center is the element, its descendant, or a part of its own label outside a link or another control. For same-origin frames, compare rounded CSS dimensions with integer offsets and check the top hit in each parent document.
- [ ] For `click`, `hover`, `check`, `uncheck` and `select`, retry `target not found`, `not visible`, `disabled`, `not stable` and `obstructed` for up to three seconds. If the action times out, include the last failure reason in the timeout error. Reject ambiguous targets, invalid selectors or arguments, and stale references immediately without retrying.
- [ ] `wait_state` with `ready` only probes actionability. It can scroll the page but does not click or retry. An unmet action check returns `"false"`.
- [ ] `fill` and `type` instead require exactly one visible, enabled, editable match. They reject native `readonly` controls and content-editable targets with `aria-readonly="true"` before changing the value. They do not check stability or whether another element covers the target.
- [ ] For an unloaded tab or a tab with an empty URL, return the tab model’s cached `title`. Otherwise, wait up to three seconds for a committed HTTP(S) document that is no longer loading, then read `document.title`. After three seconds, a committed document that is still loading is enough: one stalled resource must not make a displayed page unreadable. Without a committed document, return `target document is not ready`. The other page commands wait in the same way (`agent_tab_sleep_check.py`), with these exceptions: `count` and `wait_state` do not wait, `enpass_fill` and `enpass_second_step` require a loaded document, and `click`, `hover`, `check`, `uncheck` and `select` accept a document that is still loading after one second, so that their retries end before the request times out.
- [x] If a page process stopped, page commands on that tab return `page crashed`. `url`, `failed_requests`, `downloads` and `close` still answer. `open` and `reload` start a new page process and end this state; `back` and `forward` do so only if there is a page to go to (`agent_tab_sleep_check.py`).

`assets/shared_page.test.js` covers script-level conditions and action checks. The ignored WPE fixture in `src/engine/shared_view/fixture.rs` tests wait states directly after load. It also attaches during a same-URL reload and checks that only the new document receives the file. It does not cover socket parsing, `wait_state` during load, or the tab model’s title selection.

- [ ] `click` moves the pointer to the target with no button held, then sends a trusted primary-button press and release. Entry events report `buttons=0`, the press reports `buttons=1` and the release reports `buttons=0`.
- [ ] `click` returns JSON text `{"opened":[ROW,...]}`, advertised as `click_opened`. Each row has the `list` format and describes a tab that this click opened, oldest first. Omit tabs outside the Agent panel. The list is empty if the click opened no tab.
- [ ] `click` and `press` reply after the page has handled the input, so that a read directly after them sees its effect. End the wait at once if the page shows a JavaScript dialog, commits another document or loses its process. A page that is busy for more than one second gets the reply without a further wait; tabs that it opens later appear only in `list`.
- [ ] After a load that ends without a new document, such as a download, a 204 or a stopped load, page commands, Enpass requests and JavaScript dialogs work again on the displayed document, under its own origin. Until such a load ends, page commands wait.
- [ ] `list` rows include `opener`: the ID of the tab whose page opened this one. It is `null` for other tabs, after a restart, and when the opener is closed or is outside the Agent panel.
- [ ] `select` acts on a native select control. Select the first option with the exact value, not the label. If no option matches, the failure reason is `target not found`. If the matching option is disabled, the reason is `disabled`. On success, send bubbling `input` and `change` events.
- [ ] `check` and `uncheck` act on native checkbox and radio inputs. Click only if the input is not already in the requested state. If it does not reach that state, return `invalid argument`. A checked radio button cannot normally be unchecked by clicking it.
- [ ] `hover` moves the page pointer to the target without clicking.
- [ ] `click` and `hover` move the pointer like a hand: many timed moves from the place where browser-cli left the pointer in this tab, to a point near the center of the target. The movement takes 1.0 to 1.5 seconds. Without such a place in the view, they start at a random point. `click` holds the button for 50 to 110 ms. The path comes from the `pointer-path` crate of browser-cli (`pointer_check.py`).
- [ ] After the movement, check the target again at the pointer. If it moved or is covered there, make a short correction to its exact center, at most two times. Then fail with the reason of the target check, without a press (`check_hand` in the WPE fixture).
- [x] The page handles the last move before that check, so a target that moves away at each move never gets a press (`pointer_check.py`: 10 clicks fail with `not stable`).
- [x] Clicks leave no file descriptors open in the browser or in the page process, also when the compositor cannot show the frames of the page (`pointer_check.py`).
- [x] A page command on an ended page process fails with `page crashed` (unit test).
- [ ] If the tab closes, commits another document, shows a JavaScript dialog or loses its process during the movement, fail without a press. The movement does not hold other tabs (`pointer_check.py`).
- [ ] `click_direct` and `hover_direct` send one move to the exact center, and `click_direct` has no pause. They have the permission and signing rules of `click` and `hover` (`pointer_check.py`).
- [x] The daemon waits up to 10 seconds for these four commands. A command that waits does not hold the commands of other callers (`a_waiting_command_does_not_hold_the_next_caller`).
- [ ] `scroll` applies relative offsets `x` and `y` as signed 32-bit integers in CSS pixels. An empty target scrolls the viewport; any other target must match exactly one element. Do not apply the click target checks. A successful request returns `ok` even if the target cannot scroll farther.
- [ ] On the socket, `check`, `uncheck` and `hover` take the target directly as `argument`. `select` takes a JSON object encoded as a string with string fields `target` and `value`; `scroll` takes one with string field `target` and integer fields `x` and `y`. All five commands return `ok` as text on success.

- [ ] `press` takes one key or `Modifier+...+Key`, advertised as `press_modifiers`. Modifiers are Control or Ctrl, Shift, Alt, and Meta or Super, without regard to case. A plain key, including `+`, keeps its meaning. Shift makes a letter uppercase; it does not translate digits or symbols. The page sees the modifier state on the key events, but no separate events for the modifier keys. Send the events only to the page view, never to Browser's shortcuts.
- [ ] `press` returns `unsupported key` for an unknown modifier or key, for Control with C, X, V or Insert, and for Shift with Insert or Delete. All tabs share the engine's clipboard, so a paste could otherwise read text that the user copied in another tab.
- [ ] `value`, `attr` and `html` require exactly one match, which can be hidden. `value` returns the live value of an input, textarea or select, and `invalid argument` for other elements. `attr` takes a JSON array `[target, name]` and returns JSON text: a string, or `null` for an absent attribute. `html` returns the inner HTML.
- [x] On password inputs, inputs marked `autocomplete="one-time-code"`, and inputs on `https://github.com` with `id="app_totp"` or `name="sudo_app_otp"`, `value` and `attr` for `value` return `denied`. `html` omits the `value` attribute of these inputs, including those in templates. This does not limit `eval`, which can read the whole document.
- [ ] `fill` on a range input sends bubbling `input` and `change` events. If the input cannot hold exactly that value, return `invalid argument` without a change or an event.

- [ ] `close` with an empty argument closes only the addressed tab: an Agent-panel tab in the full build or a regular tab in the flat agent build. Keep child tabs, ordinary tabs in the full build, and private windows. If the addressed tab is the only tab in its window, open a blank replacement so the daemon stays available.

### Shared-tab screenshots

- [ ] `screenshot_element`, `screenshot_annotated` and `screenshot_full` appear in `capabilities` and use the shared-tab target rules above. All return base64 PNG on the socket, regardless of the CLI output format.
- [ ] `screenshot_element` takes a CSS selector, role target or `@` reference as its `argument`. Require exactly one match before checking visibility. Reject stale references and targets that are hidden or whose bounding rectangle is not fully inside the viewport. Return the crop in screenshot pixels without scrolling.
- [ ] `screenshot_annotated` takes an empty `argument`. On a copy of the full viewport image, outline visible interactive controls whose bounding rectangles are fully inside the viewport. Label them with the same `@` references as `snapshot`, without requiring an earlier snapshot. Do not change the DOM, scroll position or snapshot diff baseline.
- [x] `screenshot_full` takes an empty `argument` and returns the whole document at the scale of `screenshot`. Allow for the document rounding up to a CSS pixel and WebKit truncating the bitmap to whole device pixels. Do not change the scroll position, viewport or DOM. Before capture, refuse a document if its scroll dimensions, zoom and display scale predict more than 64 million image pixels. Return an error, never a cropped image.
- [ ] Successful socket replies to `screenshot`, `screenshot_element`, `screenshot_annotated` and `screenshot_full` have a 32 MiB limit. Other successful replies and all error replies have a 1 MiB limit. Measure the serialized JSON reply, including the base64 text and JSON envelope, before the trailing newline. An oversized success returns `reply exceeds size limit`.

The ignored WPE fixture in `src/engine/shared_view/fixture.rs` asserts the crop dimensions for one `@` target, a change in the annotated image, an unchanged plain screenshot after annotation, and an empty snapshot diff. The full-document fixtures check the PNG dimensions, bottom pixels, scroll position, viewport and oversized page refusal. These fixtures call the view directly and do not exercise the socket or its screenshot reply limit.

### Agent JavaScript dialogs

- [ ] Both builds advertise `dialog` and `dialog_reply` in `capabilities`. Both commands require the current Browser `instance` and an owned Agent tab. On a tab without an owner they return `denied`, and on an unloaded tab `tab is sleeping`. These commands cannot control ordinary desktop tabs or Enpass approval.
- [ ] With an empty `argument`, `dialog` returns JSON `null` if there is no pending dialog, or `{id,type,text,origin}` for a pending `alert`, `confirm` or `prompt`. `origin` is the committed HTTP(S) top-level tab origin, not the calling frame's origin.
- [ ] `dialog_reply` takes a JSON object encoded as the `argument` string. Require a string `id` and an `action` of `accept`, `dismiss` or `answer`. Require a `text` string only for `answer`, which applies only to prompts and accepts an empty string. Reject `text` for the other actions. `accept` uses the default text for a prompt; `dismiss` cancels. Do not accept automatically. Navigation, teardown and a successful reply invalidate the ID.
- [ ] If `check`, `select` or another page script opens a dialog, reply at once that the command opened a dialog. The script continues after the answer (`agent_dialog_check.py`).

### Shared-tab runtime events
- [x] At the WPE view boundary, `runtime_console` includes a console call from the initial document script, and `runtime_exceptions` includes an uncaught error from that script. Both reads return `[]` after navigation to a quiet document. Both commands return `unavailable` on a view without capture.
- [x] The page script records `log`, `debug`, `info`, `warn`, `error`, `trace` and failed `assert` calls as rows with `type` and `text`. It forwards the original calls and arguments, including passing assertions. Formatting does not inspect object properties or call object coercion methods.
- [x] The page script keeps the latest 128 rows per kind and truncates text, messages and location URLs to 1024 characters. It records caller location for the tested stack format, and records a `message` and optional `url`, `lineNumber` and `columnNumber` for the tested error and rejection events. It does not record events in subframes.
- [ ] Both socket commands accept an empty argument and return JSON array text for the selected Agent tab's current top-level document. Capture is not installed in private or ordinary desktop tabs. The WPE fixture calls the view directly; it does not verify socket parsing, tab selection or capture installation in live tabs.

Treat all page-reported runtime diagnostics as untrusted.

### Signed requests

- [x] Every shared-tab request, including `capabilities` and `list`, carries `capability`: a Pi `pcap1` token for verifier `browser` and capability `browser`. Its `op` has exactly four strings: `command`; `tab`, the decimal JSON `tab`; `instance`; and `argument`, the lowercase hex SHA-256 of the exact `argument` string. An absent `tab` or `instance` signs as `none`, and an absent `argument` hashes the empty string. Pi decides which sessions may sign; Browser does not keep a per-session allowlist or check the caller's executable. Enpass account fills also keep their installed-peer check (`shared_tab.rs`: `every_command_needs_a_fresh_capability_for_its_exact_fields`).
- [x] Verify the Ed25519 signature over `pi-capability-v1\n` followed by the original payload bytes, before parsing or dispatching the command. Check the pinned host and fingerprint, scope, exact operation, session identity and a 16-byte unused nonce. Reject issuance before the listener started or more than five seconds ahead of Browser's clock, an expired capability, and an expiry more than 60 seconds after issuance. Keep accepted nonces until they expire. Return the fixed rule text, such as `capability required`, `operation mismatch` or `capability nonce already used`. Never log the token or key.
- [x] Without a readable pin, every request returns `unavailable`. The desktop pin is set in native Certificates settings: paste both lines of `pi server key fingerprint`, review the host and computed fingerprint, then save or replace it. The pin is stored as `signed-picker-pin.txt` beside `prefs.toml` and is not in configuration backups.
- [ ] The systemd pre-start step refreshes the Agent profile pin from the Agent host's key before Browser starts.

- [ ] For `enpass_fill` and `enpass_second_step`, sign the specific command, the selected Agent tab ID, the current Browser `instance` and the exact account argument (`origin`, `username`, and `item` when present). Do not accept an item UUID added, changed, or removed after signing. A signature for one command does not authorize the other. Reject a stale instance or a tab that the signing session cannot target. Do not switch to the foreground tab or another tab on the same site. See [exact-account Enpass fill](enpass.md#agent-requested-exact-account-autofill) for document checks and fill results.

### Shared-tab capabilities and request failures

- [x] `capabilities` with `tab: 0` and an empty string `argument` returns a JSON array of command names encoded as text. Both builds list `attach`, `failed_requests`, `runtime_console`, `runtime_exceptions`, `select`, `check`, `uncheck`, `hover` and `scroll`. A listed command does not grant access to a tab, file or credential.
- [ ] Log each redirect of the main document in an Agent tab: status, old and new address without query. A checked synthetic sign-in chain gave these lines; no automatic test reads them.
- [ ] `failed_requests` with a tab ID and an empty string `argument` returns a JSON array encoded as text. For that tab's current navigation, keep up to 256 completed HTTP(S) resource failures: HTTP status 400 or higher, or a network or TLS failure. Cancellation alone is not a failure. Start an empty list on navigation and ignore late callbacks from earlier navigations. The error page of a failed load is not a new navigation, so the list keeps the failed page. This is not a persistent network log. `failed_requests` and `downloads` also answer while a JavaScript dialog is pending (`agent_dialog_check.py`).
- [x] While a tab shows the error page of a failed load, page commands other than a viewport screenshot return `page did not load: ` and the reason from WebKit (`fixture.rs`: `a_failed_load_reports_its_failure`). A load that the user stopped or that became a download keeps the old page and has no such error.
- [ ] In an Agent tab, download a response that WebKit cannot display, also without an attachment header.
- [ ] Save a download from an Agent tab in the user's XDG download directory, under the server's file name without any directory part or leading dot. If the name is taken, add a number. Never replace or open a file. Without a configured download directory, the download fails.
- [ ] Ordinary desktop tabs, also in private windows, save downloads by the same rules. `downloads` answers `unavailable` for them (`cli_page.rs`).
- [x] A sidebar notice shows each download of an ordinary tab as it runs, finishes or fails. A failure gives the reason and stays until dismissed. Without the sidebar, the notice is above the page (`desktop_downloads_check.py`).
- [x] If the first load of an ordinary tab becomes a download, close the tab, unless it is pinned, the last tab, or a popup that a script wrote content into. If a page is already displayed, the page and its address stay (`desktop_downloads_check.py`).
- [ ] `downloads` with an empty string `argument` returns a JSON array encoded as text: the newest 32 downloads of the tab, oldest first. Each row has `id`, `url`, `path`, `state` (`in_progress`, `finished` or `failed`), `bytes` and `error`. An ID is a string that is unique in the tab. URLs omit user information, query and fragment; `data:` and `blob:` URLs show only the scheme. `path` is empty until WebKit asks for a destination. The list survives navigation, but not tab sleep.
- [ ] `finished` means that the complete file is at `path`, and `bytes` is its size. A file shorter than the announced `Content-Length` is a failure; for a compressed or chunked response, Browser relies on WebKit to report an early end. After a failure, remove the incomplete file; `error` is a fixed text without page data.
- [ ] Each row has `url` without credentials, query or fragment; `method` (empty if unknown); nullable `status`; and `error` (`null`, `network` or `tls`). Do not include headers or bodies. `[]` means no failures have been recorded for this navigation. An invalid or inaccessible tab returns an error instead.

### Printing

- [x] `Ctrl+P` in a desktop window, normal or private, opens the desktop's print dialog for the active page, also when the page has the keyboard focus. The shortcut can be changed (`print_check.py`).
- [x] The printed document has all pages of the main frame, laid out for the paper and orientation chosen in the dialog, with selectable text. Margins are at least 10 mm, unless the page sets its own with `@page`.
- [x] `window.print()` in the main frame of the active tab does the same. It has no effect in a background tab, in a subframe, or in an Agent tab.
- [x] A tab has only one print dialog at a time.
- [x] Canceling prints nothing and shows nothing. If printing fails, a sidebar notice gives the reason and stays until dismissed. Without the sidebar, the notice is above the page.

### Microphone and camera

- [x] When a page in a desktop tab, normal or private, asks for the microphone, the camera or both, a bar above the page names the site of the tab and the devices, with **Block** and **Allow**. The bar does not take the keyboard focus. The page gets nothing until the user selects **Allow** (`media_permission_check.py`).
- [x] **Block** refuses the request. So does leaving the page, closing the tab or putting it to sleep without an answer.
- [x] A request in a background tab waits there until the user opens that tab.
- [x] The answer holds until the page is loaded again. Browser does not store it.
- [x] After **Allow**, a page can hold an audio and video call (WebRTC).
- [x] Requests to share the screen are refused. Agent tabs refuse all these requests.
- [x] A page without **Allow** does not see the addresses of this computer through WebRTC. It gets only the candidates of its STUN and TURN servers.
- [x] A WebRTC connection uses only the network interfaces of the default route and does not listen for TCP connections. Its sockets close when the connection closes or the user leaves the page.

### File attachment

- [x] `attach` takes a tab ID, browser `instance` and a JSON string argument `{"target":"#file","files":["/absolute/path"]}`. The signed capability authorizes these exact paths; no person selects or confirms files. Browser reads each path with its own filesystem access and follows symbolic links. Accept 1 to 16 regular files with at most 16 MiB in total, read within five seconds. Use each path's base name as the file name. Errors are `file path must be absolute`, `file unavailable`, `too many files`, `files exceed size limit` and `file count does not match field` (`upload.rs` tests).
- [x] Wait up to three seconds for a committed, fully loaded HTTP(S) document, including after reopening the same URL. After three seconds, a committed document that is still loading is enough. Then require exactly one enabled file input that matches the CSS selector in the top-level document of that origin. The input can be hidden. Do not target frames or shadow DOM. If the input has a form, its action must resolve to the same origin. A single-file input takes exactly one file (`assets/upload.test.js`; WPE `shared_document_fixture`, including attachment during a same-URL reload).
- [x] On success, set the input's files, send `input` and `change` events, and return `ok`. Do not submit the form. Do not return local paths, names or bytes.

### Launch and certificate settings

Launch uses `/usr/bin/bwrap` to mount the browser’s patched GIO TLS module only for the browser and its child processes. A missing browser module stops launch. With browser-only CA roots installed, normal browsing also uses a temporary overlay on Arch's `/etc/ca-certificates/trust-source/anchors`. The host needs working mount namespaces; custom CAs also require bubblewrap `--overlay-src` and `--tmp-overlay` and the Arch p11-kit trust-store layout. The overlay does not write system trust. WebKit still validates TLS normally; this is not a global TLS bypass.

In `about:config`, **Browser-only CA roots** lets the user select a single PEM CA certificate, review its subject and SHA-256 fingerprint, and confirm import. A root can be removed with confirmation. Import and removal require a full browser restart to take effect; the browser does not restart automatically. These roots can establish trust for any site in this browser, not only one host.

Site information offers one action, **Trust this certificate**. When the only error is an unknown CA and the site sends a CA certificate above its leaf, the approval trusts the top CA the site sends (its root, or the intermediate when the server omits the root, as Caddy's local CA does) for that hostname, so renewed leaves from that CA keep loading. Otherwise it trusts only the rejected leaf. Each approval applies only to the displayed hostname, across normal windows and containers in the profile, including containers opened later. It survives browser restarts. Private and automation sessions must not use these approvals. Approval never changes browser-wide or system trust.

Profile files use `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME` and `$XDG_CACHE_HOME`. As the XDG Base Directory specification requires, an empty variable counts as unset, so all profile files use `~/.config`, `~/.local/share` or `~/.cache` (`empty_xdg_variables_select_the_home_default`, `preferences_paths_respect_process_environment`).

### Site connection information

- [x] Site information shows the rejected certificate's hostname and SHA-256 fingerprint before offering the clearly visible **Trust this certificate** action. The prompt states that approval applies across normal windows and containers and identifies `about:certificates` as the removal page.
- [x] **Trust this certificate** applies only to the inspected leaf certificate and exact hostname in all normal browser contexts without sharing cookies or other site storage. Existing container approvals migrate to the shared list without requiring another approval. A different hostname never inherits approval; a replacement leaf inherits it only through an approved CA. The engine rejects stale actions when the tab, failed URI, or fingerprint changes. The approval button is not available in private or automation sessions. The browser-local TLS module prevents session tickets for exception-approved certificates from carrying a normal-window approval into a private window.
- [x] **Trust this certificate** on a chain whose only error is an unknown CA trusts the top CA the site sends for that hostname in one click, with no file to select (`scripts/host_root_check.py`). The rejected certificate must validate for that hostname under that CA. After restart a renewed leaf from that CA works without approval. Other hosts, sibling intermediates, other CAs, invalid dates and wrong certificate purposes do not qualify.
- [x] A safe local fixture verifies restart persistence and rejects a replacement certificate on the approved hostname and the same certificate on another hostname without contacting a live site.
- [x] A rejected main-document load shows a readable browser-generated TLS error page that identifies the failed hostname, explains the certificate problem, and directs the user to inspect the certificate in site information. The page does not provide a trust action; approval remains in browser chrome.

`scripts/site_connection_check.py --trust-rotation-only` checks the approval button, restart, alternate hostname, and replacement leaf with loopback certificates. `scripts/shared_certificates_check.py` checks sharing, migration, the admin page, and rejection after removal. It checks that a private window rejects the same certificate even immediately after a normal window connects. With the stock glib-networking 2.90.1 module, the private window instead resumed the normal TLS session. `scripts/automation_certificate_check.py` checks the saved row on `about:certs` after restart and verifies that WebDriver rejects the same certificate and cannot use the admin page. `scripts/ca_trust_check.py` checks the root list after import and removal. The `listing_*` tests in `src/engine/certificate_exceptions.rs` check the issuer, date, expiry label, and order. The fix does not disable ordinary certificate validation or change system libraries.

### Site certificate administration

In normal windows, `about:certs` and `about:certificates` open the same page. You can also open it from **Settings → Certificates → Manage site certificate approvals**. Private and automation sessions cannot see the lists on this page or use saved site approvals.

- [x] **Site certificate approvals** shows one row per saved hostname and leaf certificate pair. A leaf approval covers only that exact hostname and leaf certificate. Renewals do not inherit it.
- [x] A **Host CA root** row identifies a hostname-specific root. Its removal does not remove individual site certificates.
- [x] Rows are sorted by hostname. For each hostname, the certificate that expires last appears first. Each row shows the hostname, leaf SHA-256 fingerprint, issuer and **Valid until** time in UTC. Expired certificates stay listed with an `(expired)` label.
- [x] **Browser-only CA roots** lists each saved root separately by subject and SHA-256 fingerprint. These roots can validate certificates for any site in this browser. Manage them in `about:config`.
- [ ] Missing issuer or expiry values show `Unavailable`.

Confirm removal to delete only the selected site approval from the shared profile. Restart the browser to drop any copies WebKit already has in memory. Removal does not change browser-only CA roots or system trust.

When a normal window restores this page as its active tab, the list must appear without a tab switch (`session_check.py --case certificates` checks the empty list).

### Browser-only CA roots

- [ ] Settings lists installed browser-only CA roots by subject and SHA-256 fingerprint.
- [ ] Import first displays the parsed CA subject and fingerprint, then requires explicit confirmation that trust applies to any site in this browser and does not change system trust.
- [ ] Import and removal report that a full browser restart is required; neither action restarts the browser or makes trust decisions automatically.
- [ ] Certificate selection and CA store operations do not block the settings UI, and errors are shown to the user.

### Engine

- [x] Pages render through WPE WebKit; the binary does not link GTK, GDK or libadwaita (smoke: "binary links no GTK")
- [x] Frames reach the window as DMA-BUFs attached to the tab's Wayland surface, never read back to the CPU (smoke: "frames reach the surface as imported DMA-BUFs")
- [x] At output scale 13/12, imported WebKit buffers match the page width and height in device pixels within one pixel per axis (`scale_check.py`: `buffers are device pixels`).
- [x] At output scale 13/12, keep text and hard edges sharp when the page surface changes size. Match the WebKit buffer to the physical span between the rounded surface edges; see [scale](../wiki/systems/engine.md#scale). `scripts/page_sharpness_check.py` compares two Niri window sizes at text factor 1.35. The normalized horizontal text contrast changed by −0.6% instead of −21.3%. Neither bar scan contained midtones (40–215) after the change.
- [x] Closing the last browser window exits the process with status 0 (`scale_check.py`: `app exits after close-window`, `exit status 0`)
- [ ] WebKit runs on its own thread; a frame import blocks only that thread
- [ ] Only the active web tab in each window has a visible surface. Osso receives surface visibility changes. WebKit unmaps background views, except browser-cli tabs (Agent container, or every tab of the flat build): their views stay mapped, so their pages run as visible pages (`document.visibilityState`, animation frames, observers, timers) while another tab is shown (`background_tab_check.py`: host seat, old binary hidden, `27c5cd1` visible with frames, observers and a rAF click handler)
- [x] Internal pages hide web content; returning to a web tab restores the page at its content bounds (`config_check.py`: `config-covers-web-surface`, `switch-to-web-restores-page-at-x260-y44`, before the Firefox inset)
- [x] At output scale 1, the page frame has a blue border (`#14367b`) and a rounded upper-left corner. Pixel inspection of the release browser's `cursor_check.py` capture (`input-page.png`) found frame gray outside the arc and page white inside it; the antialiased edge was excluded from the solid-color comparison.
- [x] The corner input mask blocks only pixels outside the inner arc (`page.rs`: `corner_input_blocks_only_pixels_outside_the_inner_arc`; geometry unit test, not a seat test)
- [x] After startup, resizing the same Wayland window and switching between its open tabs do not create new Wayland registries (`presenter_lifetime_check.py`).
- [ ] An engine or surface failure is shown in the window while the display can still render, not silently ignored
- [x] If the shared Wayland connection dies, the browser logs the failure and exits nonzero without restarting (`presenter_failure_check.py`).
- [x] Page text follows the GNOME font keys `font-antialiasing`, `font-hinting` and `font-rgba-order` read at startup, as GTK applications and Firefox do. With `rgba` antialiasing, WebKit draws subpixel (LCD) text in that order on opaque page tiles; otherwise grayscale. WPE alone defaults to grayscale (`wpe_display.rs`: key mapping test; a seat screenshot with `rgba`/`rgb` showed colored glyph edges, none before the change).
- [x] Halcyon must not thicken text on transparent page layers. Use grayscale antialiasing for these layers when LCD rendering is enabled (`scripts/page_text_check.py`: transparent and opaque text differed by 0.1% in green-channel coverage, down from 43.7%).
- [x] WebGL and WebGL2 are available (`gpu_check.py`)
- [x] With the Halcyon engine, `navigator.gpu` gives a hardware adapter and device. A page can draw with depth, 4x MSAA, culling, blending, cube textures, compute passes, image uploads and render bundles on an opaque or premultiplied canvas (`webgpu_render_check.py --scene`). A rejected call reports the validation text of wgpu to the page. See the [capability matrix](../../prototypes/wpe-webgpu/README.md#capability-matrix) for missing features.
- [x] The adapter and the device report `core-features-and-limits` and no other feature. three.js draws without antialiasing when it is missing (`webgpu_render_check.py --scene`).
- [x] `adapter.limits` reports the highest values that `requestDevice` accepts, so a page can copy them into `requiredLimits` (`webgpu_render_check.py --scene`).
- **Limitation:** These values are the WebGPU defaults, also when the GPU supports more. `requestDevice` refuses a higher limit.
- [x] H.264, VP9 and AV1 video decode on the GPU through VA-API when `gst-plugin-va` is installed (`gpu_check.py` checks playback and the corresponding decoder creation during each clip: `vah264dec`, `vavp9dec`, `vaav1dec`)
- [x] A page stays responsive when a looping video moves into view while it starts (`video_loop_check.py`)
- [ ] A 60 fps page costs the browser process no more CPU than the GTK build did (`perf.py`: 2026-11-30 sample 61.7–62.0 fps, 1.8% vs prior GTK 3.9% of one core; measured, not an automated threshold check)

### Site-specific cosmetic filtering

- [ ] For HTTP and HTTPS frames, apply the bundled site-specific EasyList cosmetic selectors when the frame hostname matches a rule's domain or one of its subdomains. Hide matching elements, including elements added after the page loads. Do not apply a domain's rules to a hostname that only contains that domain as a suffix without a label boundary.
- [x] Bundle an offline-generated, maintained snapshot of the supported EasyList cosmetic rules. Refresh it from a local list and review the generated assets; the browser does not automatically download or update the list. The [offline generator contract](cosmetic-rules.md) defines the supported subset and exceptions.
- [x] A Reddit post with `"promoted":false` in its tracking metadata remains visible. If its metadata changes to `"promoted":true`, the same post disappears without a reload; the neighboring non-promoted post stays visible (`cosmetic_rules_check.py`).
- [x] Hiding a promoted feed card does not block its embedded image request (`cosmetic_rules_check.py`: the fixture proxy receives the image request while the hidden card occupies no space). This is cosmetic filtering, not a network blocker or the full uBlock Origin extension.

**Verified in the release browser:** Before filtering, both Reddit fixture ads occupied 64 px. After filtering, neither occupied any space; adjacent posts and both ads on the unrelated control host retained their original sizes. The suite also checks that the image inside the initial ad is requested on both hosts. **Repeat the GUI check:** With a built release browser, debug vpointer, bubblewrap and the private seat tools installed, run `python scripts/cosmetic_rules_check.py /tmp/cosmetic-rules-check` with a new or empty output directory. Add `--binary /absolute/path/to/browser` to test another build. The fixture uses a loopback-only network namespace and a local proxy. It checks rendered layout before and after a physical click inserts an element, using `www.reddit.com`, the exact rule domain on a nondefault port (`reddit.com:8080`), and two non-matching hosts: `www.reddit.com.invalid` (wrong suffix) and `notreddit.com` (right suffix, no dot boundary). Results and screenshots are written to the output directory. The HTTP fixture also embeds each feed under the opposite hostname to check that hiding follows the iframe’s own URL. It does not prove HTTPS, every selector, or live Reddit behavior.

### Webpage input

- [x] A right-click on an editable webpage field shows WebKit's available actions unless the page cancels its context menu. Selecting Paste inserts text in that field (`scripts/web_edit_check.py`: `menu`, `suppressed`).
- [x] Ctrl+V inserts system clipboard text, including multiline text, through WebKit's native paste event. A page can cancel the shortcut (`scripts/web_edit_check.py`: `keyboard`, `canceled`).
- [ ] Only the selected HTTP(S) tab in an ordinary desktop profile can show native JavaScript alert, confirm and prompt dialogs. Display the committed top-level tab origin separately from plain site text. Do not attribute the message to the top frame: WPE does not identify the calling frame. Exclude Agent tabs, private windows and automation. Only explicit OK or Enter accepts. Preserve edits, including empty text. Escape, Cancel, tab loss, navigation and teardown dismiss without approval (`engine/script_dialog.rs`, `browser/script_dialog.rs`).
- [x] In a page dialog, Enter accepts, except on a focused button, where it presses that button. Escape dismisses (`script_dialog_check.py`).
- [x] A page file input opens the zenity file picker in the home directory, with multiple selection when the input allows it. Chosen files reach the input; cancel selects none (`file_chooser.rs`: WPE `page_file_input_receives_the_picked_file_and_cancel_selects_none`).
- [ ] Native webpage copy and cut gestures, including applicable context-menu actions, transfer the page's offered plain text to the system clipboard. A canceled action, an empty selection, and staging or clearing a paste do not overwrite the system clipboard.
- [x] A website Copy button or menu item in the active desktop tab transfers its plain text to the system clipboard. This includes `navigator.clipboard.writeText`, `navigator.clipboard.write`, and `document.execCommand` with `copy` or `cut`, also when the page copies shortly after the click. Export only a copy that WebKit completed in the focused top frame while the user's action is still active (transient activation). Keep WebKit's permission checks and the separation between webpage and system clipboard reads. A synthetic click, a copy that the page cancels, or a direct message from the page must not replace clipboard text (`scripts/web_edit_check.py`: the `button-*` cases).

The `copy` and `canceled-copy` cases also verify a page selection copied to the system clipboard and pasted back, and an unchanged clipboard after a canceled copy. These cases do not test every Cut or menu-copy gesture. Sidebar **Paste tabs** is a separate action.

### Browser windows

- [x] `Ctrl+N` opens a window with its own sidebar, active panel and tab tree. Windows share panel definitions, containers and bookmarks (`windows_check.py`: independent rows and a shared named-container cookie and bookmark).
- [x] Removing a shared panel applies the chosen close or move action to the current window. Other windows keep their tabs and move them to a remaining panel without reloading (`windows_check.py`: close in the first window preserves the live tab in the second).
- [x] Browsing history is available in every window. Changing a window title preference in `about:config` updates all open windows (`windows_check.py`: shared history and title preference).
- [x] `Move to` offers a new window and a title-based picker for existing windows. If the source closes while the new window opens, Browser closes the empty destination without moving tabs. The move keeps the live WebKit view and container without reloading the page; hidden descendants of a folded selection move with it (`windows_check.py`: two live moves, unchanged document state and one HTTP load; `window_move_preserves_folded_subtree_and_outdents_survivors`). When a sparse selection splits a branch, direct links between moved tabs are preserved subject to the destination's depth limit, and tabs whose immediate parent stays behind become separate roots (`window_state.rs`: `sparse_window_move_keeps_direct_selected_children_in_their_parents_branch`).
- [x] Window titles follow the active tab and, by default, the active sidebar panel. `windows.update_sidebar_title` hides the panel name when off. `windows.mark_window` is off by default; when enabled, `windows.title_prefix` defaults to `[Sidebery] ` and replaces `%PN` with the panel name (`windows_check.py`; `window_title_uses_sidebery_defaults_and_expands_the_panel_prefix`).
- [x] `Reopen in` can open a copy in another normal window. The source stays open. Private windows are not listed for this action (`panels_check.py`: `check_copy_to_normal_window`).
- [x] `windows.picker_previews` defaults to off. When enabled, the picker shows screenshots of the destination windows' active web pages (`windows_check.py`; `window_title_uses_sidebery_defaults_and_expands_the_panel_prefix`).
- [x] Open windows restore with their own tabs, tree and selections. Closing a non-last window removes it from the next session; closing the last window keeps its snapshot. `Ctrl+Shift+Q` quits with all open windows in the next session (`windows_check.py`; `session_check.py`).
- [x] Moving an unopened restored tab preserves its URL, container and place in the destination without loading until activation (`windows_check.py`).
- [x] `Ctrl+Shift+P` opens a visibly marked private window. Its tabs share an ephemeral website-data store that normal windows cannot read. Closing the window discards that store. Container defaults and site rules do not apply (`private_windows_check.py`: cookie isolation with a named container and matching site rule).
- [x] Private visits and closed tabs do not appear in History, Recently Closed, or the saved window session. Browser navigation diagnostics omit private addresses (`private_windows_check.py`).
- [x] A page visited in a private window does not add its favicon to the on-disk session icon cache, even when the window closes. Visiting the same page in a normal window caches the icon (`private_windows_check.py`).
- [x] The tab menu reopens tabs in a new or existing window of the opposite kind, then removes the originals. The bookmark menu can open a bookmark in a new private window (`private_windows_check.py`).

### Input

- [x] Clicks reach the page in page-local logical pixels (smoke: "click reaches the page at page coordinates")
- [x] A drag that starts on the page reports its release outside the page (smoke in nested niri: "a drag that leaves the page still reports its release"; `input.rs` pointer test)
- [x] The right button reaches the page as DOM button 2 (smoke); buttons map to WPE numbers left 1, middle 2, right 3, back 8, forward 9 (`input.rs` tests)
- [x] A wheel notch is one WebKit scroll step (76 px in WebKit 2.54); touchpad scrolling is sent as precise pixels (smoke wheel steps, `input.rs` tests). Page steps use the logical viewport width and height as precise pixel deltas (`scroll_events_preserve_page_position_and_scroll_units`).
- [x] Keys reach the page as XKB keysyms with the hardware keycode, so DOM `key` and `code` are set (smoke: "keydown reports the key", "keydown reports the physical code"; `input.rs` tests)
- [x] Control, Shift, Alt and Super map to WPE modifier bits; a held button adds its button bit to moves (`input.rs` tests; smoke: Ctrl+A)
- [x] The page has keyboard focus after loading a URL (smoke: "page has focus after loading")
- [x] While the page has the keyboard focus, Tab and Shift+Tab move through the elements of the page, not through the browser controls (`page_tab_check.py`).
- [x] When the address field has keyboard focus, clicking a page text field sends subsequent typing to that field (`smoke.py`: `check_page_click_focus`).
- [x] The release browser shows a pointing hand over the fixture link, an I-beam over its text input, and an arrow over the empty sidebar. Verified by visual inspection of the three `scripts/cursor_check.py` hover screenshots at output scale 1.
- [x] The webpage cursor follows WebKit and Osso named cursor requests for CSS default, pointer, text and crosshair on non-link elements (`scripts/cursor_css_check.py`: distinct cursor captures, stock and private Halcyon engines; shapes inspected). The pointer returns to the original arrow after leaving the crosshair region and restores the active tab's cursor when switching tabs with the pointer stationary on the page. Named styles not available through the window toolkit and custom cursor images are not covered.

### Appearance

- [x] Forward the system color-scheme preference to web pages at startup and when it changes, independently of any forced chrome or sidebar scheme. Sites choose how to respond; the browser does not recolor them. `scripts/color_scheme_check.py` verifies `matchMedia` and computed CSS on first load, dark → light → dark without reload, and a new page.
- [ ] At startup, the GNOME desktop text factor scales the chrome's fonts and dimensions, including the sidebar, toolbar, popups, bookmarks, history and `about:config`. Apply the Wayland output scale separately.
- [x] `appearance.interface_size` (70 to 130 percent, default 100) resizes Browser's own controls in every open window at once, on top of the desktop text factor. Web pages keep their zoom (`chrome_scale_check.py`: `at 130%`).
- [x] If the desktop settings schema is unavailable, use a factor of 1.0 (`main.rs`: `missing_settings_schema_source_uses_normal_text_scale`).
- [x] Ctrl++ (or Ctrl+=) and Ctrl+- zoom the active web page in and out without resizing chrome or other tabs. Saved private-seat screenshots from `zoom_keys_check.py` in `target/zoom-keys-9lnozk8_` show the active marker at 100, 120, 144 and 120 px and the other tab at 100 px before and after. This evidence covers the fixture and key sequence, not all keyboard layouts.
- [x] Remember deliberate page zoom for the exact HTTP(S) hostname across normal windows, tabs, containers and restarts. Apply it when a document loads; do not resize already-open sibling tabs. Different hostnames, including subdomains, have separate settings. Private windows keep their own temporary preferences and do not read or change normal site zoom. `scripts/site_zoom_check.py` measures a 100 px marker after navigation and restart: 120 px on the zoomed hostname, 100 px on a different hostname, and 100 px initially in private browsing.
- [x] Open web pages with no saved zoom at the GNOME desktop text factor, including tabs opened by a page. A saved site zoom is an absolute level, not a multiplier on the desktop factor. Apply output scaling separately (`chrome_scale_check.py`: `main page`, `page-opened tab`, `saved 120% zoom`; a 100 CSS px marker measured 108 and 146 physical px at factors 1.0 and 1.35 on a 13/12 output, and 130 px with the saved level at both factors).
- [x] Preserve that initial page zoom when WebKit replaces a view during a container change (`chrome_scale_check.py`: `container replacement`).
- [x] At text factor 1.35 and output scale 13/12, keep sidebar width, toolbar height and address field height within 2 physical px of the live Firefox reference below (`chrome_scale_check.py` measures the private seat only).
- [x] At output scale 13/12, default-density single-line unpinned tabs have a physical pitch of 35 px at text factor 1.0 and 47 px at 1.35. Match these pitches both without pinned rows and below two pinned rows, without reducing the tab plates from 34 and 45 physical px, respectively (`chrome_scale_check.py`: four consecutive intervals per case and active plate height).

**VERIFIED:** The saved comparison uses a live Firefox screenshot with Sidebery and a private Cage/Niri browser seat. The recorded desktop settings were GNOME `text-scaling-factor = 1.35` and `font-name = 'Inter Variable 11'`. The private seat used text factor 1.35 and output scale 13/12.

| Measurement (physical px) | Live Firefox | Private browser seat |
|---|---:|---:|
| Sidebar width, excluding the window border | 297 | 297 |
| Toolbar height, excluding window decoration | 58 | 58 |
| Visible address field height | 47 | 47 |
| Unpinned tab pitch (no pinned rows in the seat check) | 47 (reference below pins) | 47 |
| Unpinned tab pitch below two pinned rows | 47 | 47 |
| Navigation icon pitch, mean across the first four panels | 46.7 | 45.7 |
| Pinned icon horizontal pitch, mean across sampled columns | 46.8 | 48.0 |
| Sidebar search icon ink width × height | 20 × 20 | 20 × 20 |
| Reload icon ink width × height | 20 × 19 | 18 × 19 |
| Tab label cap height | 16 | 16 |
| Address text cap or digit height | 17 | 17 |

**VERIFIED:** The Firefox address height uses the visible field rim. The seat measures the visible rim and fill; counting a fringe that differs from the toolbar by one RGB level gives 48 px instead of 47. At text factor 1.0 on the same output the toolbar and field remain 43 and 35 px. The horizontal pinned icon measurement does not measure vertical pitch between pinned rows. The comparison did not measure the page corner radius. These are size measurements, not evidence of control alignment or pixel-perfect parity.

**VERIFIED:** On the private seat at output scale 13/12, four intervals across five adjacent unloaded unpinned tabs independently measure 35 px at text factor 1.0 (previously 36) and 47 px at 1.35 (previously 48). Each interval has the same pitch with no pins and below two pinned rows. Active tab plate heights remain 34 and 45 px, respectively; the first unpinned favicon position is unchanged. The 1.0 target comes from the historical private Firefox capture, not the live 1.35 screenshot.

Local evidence (not tracked): `/tmp/firefox-sizes-live/measurements.md`, `pixel-measurements.log` and `compare.png` in the same directory; `/tmp/browser-chrome-size-deltas-kloagacr/measurements.md` for the toolbar and field comparison; `/tmp/browser-tab-pitch-0yds80cj/` for the baseline and corrected multi-row seat captures, logs and `results.json`.

- [x] The tab sidebar supports Compact density and a light Plain theme (`appearance_check.py`: `chrome`).
- [x] The sidebar (panel buttons, pinned tabs, tab list, history, bookmarks, bottom buttons, tab previews and notices) stays dark when Browser's other controls are light, because website icons look better on it. `sidebar.color_scheme` is `dark` by default. Its menus and the panel editor follow Browser's other controls (`theme_check.py`; `appearance.rs`).
- [x] Website icons are scaled to the exact pixels they cover, with color weighted by opacity, so an icon with transparent surroundings has no dark edge on a light background (`favicon_edge_check.py`; `site_icon.rs`).
- [x] A website icon that does not show on its background gets another lightness, for each background: light gray instead of black on the dark sidebar, dark gray instead of white in light address suggestions. Its hue, its transparency and the differences inside it stay. An icon keeps its colors if at least 4% of its area has a contrast of 2:1 or a vivid color. An icon has the same colors in a selected row. The icon files do not change (`favicon_contrast_check.py`; `visible_icon.rs`).
- [x] Every other part of Browser's own window is light or dark with the system: at the first frame of a start, and at once while a window, menu, dialog or settings page is open. Settings > Appearance > Theme (`appearance.color_scheme`: `system` by default, `light`, `dark`) overrides the system for Browser's controls. Websites always follow the system. The sidebar's `ff` color scheme is the scheme of Browser's controls (`theme_check.py`; `scheme.rs`).
- [x] Browser reads `~/.config/noctalia/colors.json` at startup and once per second. `mPrimary` sets the chrome accent, including light and dark sidebar highlights, focus rings, checked boxes and primary buttons. `mOnPrimary` sets check marks and primary button text; black or white replaces it where it has less than 3:1 contrast on `mPrimary`. Accent text, icons, outlines and drop lines are darker or lighter where they would have less than 4.5:1 (`noctalia.rs`: `accent_text_is_readable_in_the_light_scheme_of_ayu`, `the_accent_of_a_light_desktop_is_readable_on_the_dark_sidebar`). Changes apply to open windows without a restart. Removing the file restores the original GPUI theme colors and built-in colors, including `#146fd9` for light sidebar highlights and `#47cfff` for dark ones, which also apply until the first valid pair. Invalid data or read errors leave the last valid pair in use, and a recreated file applies again.
- [x] Settings has an app-wide `appearance.highlight` choice. `system` is the default and follows Noctalia as above. `blue` uses `#366ffb` with white text, overrides Noctalia and stays in force when the palette changes or disappears. A change applies to every open window at once and survives a restart. Returning to `system` uses the latest valid pair. It does not affect web pages, or container, panel and tab colors (`noctalia.rs`: `blue_overrides_noctalia_and_survives_restart_until_system_is_selected`; `highlight_check.py`).
- [x] Buttons, cards, text fields and the active tab use the metal style of the shared `gpui-widgets` library (thin edges, short shadows, small gradients), in the highlight color. Dialogs, menus, popups, tab previews and notices are raised plates; the address field and other framed inputs are wells with one thin accent line while focused and no ring around it. An active-tab color set in `sidebar.style_variables` replaces the metal. Web pages do not change (`controls.rs`; `highlight_check.py`, `tab_menu_check.py`).
- [ ] Set the sidebar font size independently of the browser toolbar. Use Sidebery’s seven sizes and default to medium.
- [x] Tab titles default to one line. Support word wrapping and character wrapping that preserves Unicode graphemes. Expand each row only for the lines it uses, up to the configured limit (`appearance_check.py`: `typography`; `appearance.rs`: typography tests).
- [x] Tab close controls support Always and None in addition to default Hover (`appearance_check.py`: `typography`, `close-hidden`).
- [x] When an enabled popup preview cannot appear on the page, use inline mode by default. Inline mode can show the title without a snapshot (`appearance_check.py`: `preview-without-image`).
- [ ] Include the URL in inline captions when enabled.
- [x] With popup fallback disabled, show the normal tooltip instead (`appearance_check.py`: `preview-fallback-disabled`).
- [ ] Offer sidebar font family, density, Proton/Plain theme, dark/light/system/browser color scheme, and animation controls in `about:config`. Keep Proton, default density and the dark scheme by default.
- [x] Hide the tab-list scrollbar by default, even on overflow. Wheel scrolling and keyboard navigation still reveal tabs outside the viewport (`tab_scrollbar_check.py`).
- [x] Show a scrollbar only on overflow when `sidebar.show_scrollbar` is enabled. Hide it again when the list shrinks to fit, including at fractional scale (`tab_scrollbar_check.py`).
- [x] An enabled plain scrollbar can move to the left and use the wider thumb. Dragging that thumb can reveal a tab below the viewport (`appearance_check.py`: `chrome`).
- [ ] When enabled, use a thin, right-side plain scrollbar unless settings select another width, side, or the fading overlay.
- [x] Show the tab tooltip after the selected delay; dismiss it when the pointer leaves the tab (`appearance_check.py`: `tooltip`).
- [ ] The tooltip displays the configured URL and container details. Eager updates bypass the 100 ms default delay.
- [x] The hovered tab's WebKit snapshot appears in popup or inline mode without activating that tab. Honor the hover delay and popup pointer following. Ignore snapshots from previous hovers (`appearance_check.py`: `popup`, `inline`; `tab_preview.rs`: `an_old_snapshot_cannot_replace_the_current_hover_even_for_the_same_tab`).
- [ ] Provide preview captions, size, side, position offsets, right crop and inline fallback controls. Keep previews off by default, with popup mode selected.
- [x] Format selected tab URLs, titles or named templates in display order. Apply the configured bullet for multiple tabs and indent only under copied ancestors. Use the same formatter for the tab menu's Copy URLs and Copy titles actions (`copy_tabs.rs`: `copies_selected_ancestors_in_tree_order_with_literal_values`; `appearance_check.py`: `copy`).
- [x] When unread marks are enabled, mark background-created tabs until selected (`appearance_check.py`: `adornments`, `bookmark-unread`, `history-unread`).
- [x] Badge rules can match URL, title and pinned state, and show a captured or fixed value. Downgrade urgent valued badges on selection and remove valueless badges when the tab is selected or unloaded. The default rule applies to an inactive title change after five seconds of inactivity (`tab_adornments.rs`: badge rule tests; `appearance_check.py`: `adornments`).
- [x] When domain coloring is enabled, tint rows on the same domain consistently across paths (`tab_adornments.rs`: `paths_of_one_domain_share_a_color`; `appearance_check.py`: `adornments`).
- [ ] Offer optional branch tints by domain or root URL and individual tinting by container. Keep both automatic coloring modes off by default; inherit the closest custom ancestor color by default.
- [x] Stack dismissible sidebar notices. A close of multiple tabs together offers Undo for that group, not for the most recent unrelated close (`appearance_check.py`: `notices`).
- [x] Keep notices visible while the pointer is over the stack (`appearance_check.py`: `notices`).
- [ ] Do not show a switch action on a badge notice for the active tab.
- [ ] Show a progress notice while clearing local favicons. Its Cancel action stops the remaining work; it does not restore icons already deleted.
- [x] Middle-click the tab audio badge to pause or play audio and video in the main document and same-origin frames. Left-click to mute or, if paused, resume (`appearance_check.py`: `media`, `framed-media`).
- [ ] Show a distinct paused badge. Resume only the media elements that the browser badge paused.
- [x] Badge rules can capture a value named `v` in alternative patterns (`tab_adornments.rs`: `a_badge_captures_the_value_from_either_alternative`). The native rule engine uses Rust regex syntax and does not support all JavaScript regex features. Badge foreground and background accept literal named, hex, RGB and HSL colors, including alpha (`style_variables.rs`: `literal_colors_share_one_rgba_representation`).
- [ ] A matching badge notification can switch to its tab.

### Accessibility

- [x] Each clickable control in Browser's own interface has a role and a name that says what it is or what a press does: tabs, toolbar, panels, menus, dialogs and settings, in both builds. A tab, its Close, Fold and audio buttons use the tab's title. Private windows use the same names, because the window title already shows the page title (`accessibility_check.py`: "each with a name").
- [x] A press from an accessibility client does what a mouse click on the control does: a tab is selected, also when its audio button covers its centre or the end of the list cuts it; Close closes its tab, also while the button is not shown; Back goes back; Site information opens. The press also closes an open popup, as a click outside it does (`accessibility_check.py`).
- [x] A mouse click where Close is not shown, and no other button of the tab is, selects the tab (`accessibility_check.py`: "where Close is hidden").
- [x] A press on a control that a menu or a page dialog covers has no effect (`accessibility_check.py`: "behind the menu", "behind the dialog").
- Web pages are on the accessibility bus as applications of their own, from WPE. Browser does not change them.
- [x] An accessibility client can connect after the first page closed: WPE offers only the open pages and the browser continues (`accessibility_check.py`: "the first client finds only the open page").

### Sidebar and panels

- [x] Start with five tab panels, in order: Tabs, Reddit, Youtube, Globalcomix, Agent. Keep the first four panels' original IDs and existing default-container preferences (`prefs.rs`, `panel_layout.rs`).
- [x] The nav Add Panel button and a panel's **New panel** action open the editor. Set the name, built-in Sidebery icon, color, default container, cycling exclusion, automatic-switch lock, keep-nonempty flag, and new-tab shortcuts there. The name can be changed in **Panel settings** (`panels_check.py`).
- [x] **Move to → New panel** creates a panel and moves the selected tabs and their folded descendants there. Visible unselected descendants stay in the source panel. Do not open an extra blank tab (`panels_check.py`; `tabs/commands/move_items.rs`).
- [x] Drag a panel button onto another panel button to reorder the panels. Reordering and renaming do not change a panel's ID or its tabs (`panels_check.py`, `panel_layout.rs`).
- [x] **Remove panel** asks whether to close its tabs or move them to a remaining panel. Leave at least one panel besides Agent; the Agent panel has no **Remove panel** action. Moving tabs preserves their branch and pinned state (`panels_check.py`, `tabs/menu.rs`).
- [x] Save panel definitions and order in `prefs.toml`; restore them at startup (`panels_check.py`, `prefs.rs`).
- [x] Restore a pinned opener’s link to its automatic group in each panel. New children reuse the restored group (`previous_session.rs`: `restores_group_links_with_the_new_ids_and_group_panel`).
- [x] Restore tabs into their saved panel identities after renaming and reordering panels. Keep the original session keys. If a saved panel was removed, restore its tabs in the active remaining panel (`previous_session.rs`, `panels_check.py`).
- [x] A keep-nonempty panel replaces its last closed regular tab with a blank one in its default container (`panels_check.py`).
- [x] Configured search, remute audio, collapse and expand controls perform their respective actions (`panels_check.py`).
- [ ] `sidebar.nav_layout` defaults to `panels add_tp sp-0 settings`. Inline mode puts overflow in the hidden-panels picker; non-inline mode shows spacers and delimiters and wraps.
- [ ] Show nonzero counts by default. Empty-panel visibility and empty-panel cycling exclusion are separate options. The picker can select hidden panels. Preferences control the Bookmarks, History, and Recently closed launchers.
- [ ] New-tab shortcuts accept a full URL, `container:<id>`, or `container:<id>@<URL>`; separate shortcuts with spaces. Ctrl-click on the main plus opens a child.
- [ ] The dark Sidebery-style sidebar has no separator border. Navigation buttons and pinned tiles share a grid; ordinary tree rows keep the default Sidebery density. The history and settings controls are on the right; search remains available via Ctrl+Shift+F
- [x] The active panel has the lighter `#444444` background; an inactive pinned tab has no tile background and shows its panel-colour underline (`sidebar_check.py`: `ctrl_t`, `pin`)
- [x] The nav bar displays tab counts, hides empty panels by default and lets the user select a hidden panel (`sidebar_check.py`: `move_panel`).
- [x] When the active Tabs panel is filtered, show its match count in place of its total (`panels_check.py`: `check_nav_controls`).
- [x] Named Bookmarks show totals, or the active panel's filtered count. Hide zero counts. A matching folder counts once, not its descendants, even when expanded. Recent view counts matching links only (`bookmark_copy_count_check.py`; `bookmarks_panel.rs`: search count test).
- [x] The Remute launcher pauses and resumes same-origin frame playback on middle-click. For the panel audio badge, middle-click pauses and left-click resumes (`panels_check.py`: `check_framed_media`).
- [x] Right-click the panel audio badge to activate its first media tab. If it is already active, return to the most recent other tab that still exists in the same window, including tabs in other panels and unloaded tabs, regardless of the plain active-tab click preferences (`panel_audio_history_check.py`).
- [ ] The launcher resumes only when exactly one tab is paused and no tab is audible. Exclude global pins from a panel's audio scope.
- [x] The hidden-panels popup occludes the rows below and dismisses on outside mouse-down, including on the native page (one-off popup seat probe, 2026-11-30; no tracked regression test)
- [x] Switching between Tabs and Reddit restores the Tabs panel's last active tab (`smoke.py`: "switching panels restores the Tabs panel's last tab")
- [ ] Tab rows show the favicon, title, tree indent and guides, loading indicator, audio/mute control and active highlight
- [x] When a tab opens, its row grows and fades in. When a tab closes, its row shrinks and fades out. The rows below and the new-tab button move with it, also in a scrolled list. Folding, moving tabs and switching panels stay instant. `sidebar.animations` turns the motion off and `sidebar.animation_speed` sets its time: 120, 160 or 200 ms (`row_motion_check.py`; `sidebar/row_motion.rs` unit tests).
- [x] Click selects a row (`smoke.py`: "clicking a tab row switches page and URL", "switching back shows the probe again")
- [x] Middle-click closes a row; the close button appears on hover and closes a row (`smoke.py`: "middle-click closes a tab"; `sidebar_check.py`: `close_button`, `close_parents`)
- [x] Drag a tree tab into the pinned grid above the tree; its favicon tile selects the page (`sidebar_check.py`: `pin`)
- [x] A late 404 from `/favicon.ico` must not remove the inline icon selected by the page (`pinned_favicon_restore_check.py`).
- [x] A pinned page that changes its path or fragment with `history.replaceState` keeps its favicon on the tile and in the saved session. Restarting with the pin inactive shows the icon without fetching the page (`pinned_favicon_restore_check.py`).
- [x] When the page replaces its SVG favicon with an inline JPEG and changes the fragment from `#/` to `#/login`, the same pinned tile shows the JPEG. The saved tab references both the updated URL and the matching icon (`favicon_replacement_check.py`).
- [x] Show the top document’s percent-encoded `data:image/svg+xml,` favicon on a pinned tab, including on a URL with a fragment (`favicon_replacement_check.py`).
- [x] When the top document inserts and then replaces an inline PNG favicon after load, the same pinned tile shows first the red icon and then the blue icon without repinning. The saved session points to the matching PNG at each step (`favicon_replacement_check.py`).
- [x] After navigating the same pinned tab from an inline favicon to a page with a normal linked PNG, the tile displays the linked icon and the saved tab references it (`favicon_replacement_check.py`).
- [x] With default settings, the same pinned tile appears in the Tabs and Reddit panels. Dragging it below a root tab returns it to the tree and removes the empty pinned grid (`sidebar_check.py`: `pin`).
- [x] Click a parent's favicon to fold or unfold the branch. Its count includes descendants inside an already folded child, but excludes other roots. Unfolding the parent preserves the child's fold (`sidebar_check.py`: `folding`).
- [x] A direct close cannot close the last tab, by button or middle-click (`smoke.py`: "the last tab cannot be closed"; `sidebar_check.py`: `close_button`)
- [x] Right-clicking the close button on a branch that contains every tab leaves its parent and child open. With another root tab present, the same gesture closes the branch and leaves that root open (`sidebar_check.py`: `close_last_branch`).
- [x] Dragging a parent to another panel keeps the child nested. Both pages retain text changed by a click before the move. The saved session records the same two tab IDs and parent link in the destination panel (`tree_check.py`: `panel_drop_start`).
- [x] Moving a branch across panels preserves distinct container assignments on its parent and child. On the same unassigned host, each tab sends its own cookie and reads its own local storage (`containers_check.py`: `check_moved_branch_containers`).
- [x] Moving a parent and child between panels in the same window preserves each tab’s Wayland rendering surface. A one-off `WAYLAND_DEBUG=client` trace of `tree_check.py`’s `panel_drop_start` on December 2, 2026 identified each page by pointer entry and DMA-BUF attachment. Cedar remained on `wl_surface#77` and Delta on `wl_surface#81`; neither surface was destroyed or recreated across the move. The standard case does not check protocol IDs.

### Sidebar header alignment

- [x] A single horizontal navigation row and the main toolbar start and end on the same physical pixel edges. The Settings gear and Back glyph optical centers differ by at most one physical pixel at GNOME text factors 1.0 and 1.35 on a 13/12-scale output (`sidebar_header_check.py`).
- [x] Wrapped navigation keeps the first row aligned and adds rows at the existing button pitch. The Settings gear opens Preferences when it wraps to the second row. Vertical left, vertical right, and hidden modes retain their layout. Sidebar width, toolbar and address heights, and page origin do not change (`sidebar_header_check.py`).

### Sidebar mouse and shortcuts

- [x] The nav wheel does not switch panels by default. When enabled, it switches between visible panels. Horizontal scrolling can switch panels and restrict a continuous gesture to one switch (`mouse_check.py`: defaults and horizontal panels; `sidebar_check.py`: `wheel`).
- [x] A configured wheel preselection highlights a tab without activating it. Leaving the sidebar activates it (`mouse_check.py`: wheel, hold, and sweep).
- [ ] Wheel controls also cover global cycling, pinned groups, hidden rows, unloaded tabs, and an area for ordinary scrolling. See the [coverage matrix](../wiki/systems/sidebar-input-coverage.md) for proof by setting and current differences.
- [x] By default, middle-click closes an unpinned tab, double-click or middle-click on blank panel space opens a tab, and middle-click on the new-tab button opens a child (`mouse_check.py`: defaults; `sidebar_check.py`: `close_button`, `middle_plus`).
- [x] A configured right hold runs its action without opening a context menu. A middle-button sweep highlights the range and closes it on release (`mouse_check.py`: wheel, hold, and sweep).
- [ ] The user can configure press-versus-release activation and closing, tab-click actions, repeat activation, and the actions on navigation buttons.
- [x] `about:config` has a Shortcuts section. A user can assign, clear, or reset a chord. Invalid or duplicate chords do not change the persisted binding. A saved chord takes effect immediately and stays assigned after restart (`mouse_check.py`; `prefs.rs`: `shortcut_edits_validate_persist_and_reset`).
- [x] On Linux, Ctrl+E toggles the sidebar, Alt+Period/Comma switches tab panels, Ctrl+Space opens a tab in the panel, and Ctrl+Shift+Space opens a sibling after the active branch. Alt+Down selects a row without activation and Alt+Space activates the selection (`mouse_check.py`: defaults and tree shortcuts).
- [x] Rebound commands open first and last children, activate the parent or the preceding active tab, fold or expand a branch, move a tab up, and focus the sidebar search (`mouse_check.py`: defaults, restart, and tree shortcuts).
- [x] Every shortcut of Browser and the sidebar is on the Shortcuts page of `about:config`, by group. A recorded key works at once in every window and is saved in `prefs.toml` as `"shortcuts.<id>"`: text for one key, empty for no key, a list for several (`settings_check.py`; `prefs.rs`: `shortcuts_written_by_hand_load_and_survive_other_edits`).
- [x] A key that another action has is taken only after the user agrees, or when `prefs.toml` gives it. The other action loses it (`settings_check.py`).
- [x] Refuse keys that web pages need: keys that type or move the caret, Enter and Tab without Ctrl, Alt or Super, and Ctrl+A, C, V, X, Z and Ctrl+Shift+Z. Escape always closes what is open. Function keys can be given (`shortcut_table.rs`: `keys_that_type_or_edit_in_web_pages_are_refused`; `settings_check.py`).
- [x] The Shortcuts page names saved shortcuts that are not in use, such as two actions with one key. Their other settings stay in effect (`settings_check.py`).
- [x] Recording a key stops when another tab or settings page is shown (`settings_check.py`).
- [x] Tab-selection commands such as Copy, Pin, and Move to Panel use the shown tab selection first. With no shown tab selection they use the active tab, even if an auxiliary panel or filter hides it (`command_targets_check.py`: History copy and move, Bookmarks copy, and filtered copy).
- [x] The move-to-active command requires selected tabs and uses the first selected tab's panel. The parent shortcut does nothing when the tab tree is off or a Bookmark or History entry is selected (`command_targets_check.py`).
- [x] Numbered moves skip the source slot and append the selected tabs plus their folded descendants to the destination. Visible unselected descendants stay in the source. Direct parent links within the moved selection remain contiguous in tree order, subject to the destination depth limit; selected tabs whose parent stays behind attach at the destination (`moving_sparse_selection_keeps_direct_child_links_contiguous`). Move-to-active uses the same target rule. Move to Start and Move to End also use that rule for multiple targets, but carry the whole branch for a single target (`tabs/commands/move_items.rs`; `command_targets_check.py`).
- [x] Edit Title can reveal the active tab for inline editing when the current view hides it. Enter saves only the first target (`command_targets_check.py`: edit title from History and selected branch).
- [x] Sidebar selection commands use the shown view. Ctrl-click and Shift-click can include the active tab when starting a selection without changing the active page. A right-button sweep selects a range and opens its menu on release by default. Show a count for nonempty selections by default and hide it when selection clears. The seed, menu and count settings are in `about:config` (`mouse_check.py`: selection sweep checks zero, one, and two selected rows; `mouse/selection.rs`: selection unit tests).
- [x] Search up/down selects visits in visible History order. Shift+F10 opens the selected visit menu. Taking a menu action ends the query unless `search.menu_trigger` is enabled (`search_check.py`: History result menu and configured tab result menu).
- [x] The same-type search policy keeps the query when switching named bookmark panels, but searches only the target folder. The linked bookmark shortcut opens the current tab panel's subpanel and moves up its folder path until the top level, where the shortcut closes it (`search_check.py`: named bookmark roots and linked bookmark subpanel).
- [x] Numbered tab shortcuts include folded descendants and begin with panel-local pins, but exclude global pins. The unpinned-only commands skip all pins (`commands/selection.rs`; `mouse_check.py`). With panel-local pins shown as rows, switching panels hides the other panel’s pins and excludes them from its numbered shortcuts (`keys_check.py`: `panel_local_pins`).
- [x] The panel-settings shortcut opens the editor for the current or selected stable panel ID (`mouse_check.py`).
- [ ] Numbered panel shortcuts use the saved mixed panel order regardless of hidden state. The navigation plan preserves mixed input order (`panel_nav/keyboard.rs`); the panel layout must supply the saved order.
- [x] Panel step and selection shortcuts visit hidden entries at the picker, or after visible entries in inline mode, and reveal the picker when they land on a hidden entry. Panel loops can skip hidden entries (`keys_check.py`: panel navigation).
- [x] The previous-panel shortcut can return to a named Bookmarks or History panel. The tab close fallback remembers the preceding tab panel instead (`mouse_check.py`: named History; `keys_check.py`: separate panel histories).
- [x] Close-above, close-below, and close-other shortcuts do nothing unless the displayed panel contains the active unpinned tab. They do not close tabs while Bookmarks or History is shown (`commands/scopes.rs`; `keys_check.py`: close scopes).
- [ ] The dedicated panel-close command closes the active tab if there is no selection, including in Bookmarks and History. A bookmark selection is handled as bookmarks, not as tabs.
- [ ] Select All includes panel-local pins and folded bookmark descendants. In tree mode, branch selection includes each selected branch and selecting children expands the first selected parent. In flat mode neither command follows stored ancestry. Fold commands apply to selected bookmark folders and activate the tab branch root if a fold hides the active page. Expand reveals folded ancestors and uses the configured auto-fold policy.
- [x] Lock Selection can retain selected bookmarks when the normal selection changes. History and navigation selections do not support locking (`bookmarks_panel/selection.rs`: bookmark-lock test).
- [x] When an empty-panel click or the new-tab-in-panel shortcut uses the **New tab button** position, it follows the main New Tab button's separate placement setting (`keys_check.py`: button placement).
- [x] After-position bookmark and History clicks insert on the next row for a nested branch. With a pinned active tab or an active tab from another panel, they append to the destination panel. A top-level branch remains contiguous (`commands/links.rs`: mouse opening placement tests; `command_edge_check.py`: both buttons in both views).
- [x] A pinned opener's new-group-tab shortcut opens the new tab as the next pin in the same container (`keys_check.py`: panel-local pins; `mouse_check.py`: regular opener).
- [x] Wheel isolation applies only to global pins. Wheel preselection advances from an existing selection before it uses the active tab. The initiating mode's delay pauses the next relative switch in either mode (`mouse/wheel.rs`: scope, preselection, and delay tests).
- [x] Activate targets an open window picker or a focused tab, Bookmark, or History menu item before sidebar rows. Reset closes context menus before it clears selection, clears search, or closes the linked bookmark subpanel and sidebar popups (`keys_check.py`: keyboard menus and window picker; `tab_menu/keyboard.rs`).
- [x] Unload Other Tabs uses the selected tabs' panel and preserves all selected tabs (`commands/scopes.rs`: selection and panel scope test).
- [ ] Unload Inactive Panels skips the shown tab panel (or the active tab's panel in auxiliary views) and includes panel-local pins.
- [ ] Hide Panel acts on the selected navigation item, or the shown named panel when there is no navigation selection.
- [x] Scroll to Bottom reaches the oldest History records, not only loaded pages (`keys_check.py`: History bottom).
- [x] Group shortcuts derive the title from the grouped tabs without the optional menu dialog. They also create a group in flat mode and from pinned targets. Only Group and Activate activates the group (`commands/group.rs`; `command_targets_check.py`).
- [x] Flatten makes the selected branches siblings at the shallowest target's level. Sorting a single panel-local pin sorts only the pins of that panel (`tabs/commands.rs`).
- [x] Named-template shortcuts use the same clipboard formatting settings as the tab and bookmark menus and honor the current selection. The last colon with content on both sides separates the name from the template. Copy shortcuts use a shown bookmark selection. Title and URL shortcuts also use the copy format settings (`search_check.py`: named bookmark template; `bookmarks_panel/selection.rs`: copy format unit tests).
- [x] Rebindable Duplicate and pointer duplication copy the source tab's back/forward history into a distinct tab in the same container. The shortcut copies only the target tabs, not unselected folded descendants. Double-click and both long-click gestures can clear cookie records for the tab’s registrable domain from that tab's session, not cookies for unrelated domains (`mouse_check.py`: duplicate history, pinned duplicate, and three clear-cookie gestures). Firefox's first-party-domain lookup is not available in WPE.
- [x] Configured vertical wheel switching in a filtered tab view uses only matching unpinned tabs and any shown pins. Switching stays disabled by default (`search_check.py`: filtered wheel switching).
- [x] Middle-click on a new-tab button can apply its URL or container to the selection and its folded branches instead of opening a child (`mouse_check.py`: retarget folded branch).
- [x] Move Up and Move Down carry selected branches as a block across visible rows and the pin boundary. They select the moved block and briefly protect that selection from a click reset. Moving down past the last global pin from an auxiliary view unpins into the first tab panel. Indent keeps adjacent selected siblings at the same depth, and Outdent preserves sibling order. Both write the new parent's custom color to the moved branch if inheritance is enabled (`commands/tree.rs`: movement unit tests; `command_targets_check.py`; `command_edge_check.py`).

See the [Wave 3 coverage matrix](../wiki/systems/sidebar-input-wave-3.md) for proof by audit row and remaining differences.

### Address commands

- [x] `=` in the address bar offers named tab groups from this window and other normal windows. Private groups are available only in their own window. Choose a group to move the active tab and its branch there without reloading the live pages (`panels_check.py`: `check_remote_group_move`).

### Containers

- [x] Each named container has its own persistent cookies and site storage. Data goes to `$XDG_DATA_HOME/browser/containers/<id>/data`; cache goes to `$XDG_CACHE_HOME/browser/containers/<id>` (`containers_check.py`)
- [x] Tabs with no container share one persistent session across panels. Data goes to `$XDG_DATA_HOME/browser/no-container/data`; cache goes to `$XDG_CACHE_HOME/browser/no-container` (`containers_check.py` verifies restart; smoke verifies sharing across panels)
- [x] After a stop and start, and after a crash, a site has the same cookies as before, also those without an end date. They are in `session-cookies.json` beside the cookie database, which only the user can read. A cookie that the site deleted does not come back. Private windows save nothing (`site_data_check.py`)
- [x] After a stop and start, and after a crash, a site has the same `localStorage` and `sessionStorage` as before. A change in the last moment before the stop can be lost. Private windows save nothing (`site_data_check.py`)
- [x] A tab that wakes from sleep, and a closed tab that the user opens again, have the same `sessionStorage` as before (`site_data_check.py`). A change of the container drops it (`engine::tab_unload` unit tests)
- [x] Other users of the computer cannot open `$XDG_DATA_HOME/browser` and `$XDG_CACHE_HOME/browser` (`site_data_check.py`)
- [x] Edit `$XDG_CONFIG_HOME/browser/containers.toml` and restart to change definitions. An entry is `[[container]]` with `id`, `name`, `color`, `icon` and optional `sites`. Colors are `blue`, `turquoise`, `green`, `yellow`, `orange`, `red`, `pink`, `purple` and `toolbar` (`containers.rs` and `containers_check.py`)
- [x] The Firefox importer skips identities with a missing or `false` `public` flag. An explicit non-boolean flag stops the import before it replaces the existing configuration. The importer also preserves the configuration if a public container has no usable name, an unsupported color, or a non-string icon. A missing `storage-local-data` assignment store stops the import without replacing the configuration; an empty store is valid. Firefox `gray` maps to `toolbar` (`test_import_firefox_containers.py`).
- [x] The new-tab menu can create a named container and open the new tab in it without restarting. The first HTTP request uses the user-agent override (`containers_check.py`: `check_live_container_edit`).
- [ ] The new-tab menu opens a blank tab in a chosen container or no container, or opens the container or shortcut editor. The editor changes names, icons, colors, host rules, proxy URI and user-agent overrides without restarting. Creation uses a blue fingerprint by default.
- [x] After confirmation, removal closes that container’s tabs and clears its panel references, including tab-panel settings saved in converted Bookmark panels, without erasing its storage. Other containers stay open (`containers_check.py`: `check_live_container_removal`; `panel_layout.rs`: `removing_a_container_clears_settings_saved_in_a_converted_panel`).
- [ ] Container menus use configuration order by default. `containers.sort_by_name` orders names alphabetically.
- [ ] Site settings on a web tab edits host-based reopen rules. Panel rules start with the tab’s host and can instead match URL text or a regular expression. The optional Open copy in container action opens a copy and leaves the original tab open.
- [x] Site settings lists every container and every panel, each with **None**, as visible single-choice rows with the current choice marked. **Only root tabs** is a checkbox, and the URL pattern is optional; both show only when a panel is chosen. One **Save** applies both rules and closes the popup; a changed container reopens the tab in it. `panels_check.py` (`check_site_route_and_group`) covers the panel path.
- [x] Site rules match the host and its subdomains, including subdomain labels with any character a WHATWG host allows (for example `a~b`). The longest match wins. Unassigned hosts stay in the current container (`containers.rs`, `engine/sessions.rs`: the WebKit filter agrees with the routing rule, and `containers_check.py`)
- [x] A top-level navigation to an assigned site switches the tab before sending a request to that site in the wrong session. This includes a redirect during a new tab's first load. It preserves the tab ID, row and branch position. Subframe navigations cannot switch the tab (`containers_check.py`: `check_redirect`, `check_symbol_subdomain_redirect`)
- [x] Page-opened tabs inherit the opener's container unless a site rule overrides it. Blank tabs use `panels.<panel>.default_container` in `prefs.toml`; all panels default to no container (`prefs.rs` and `containers_check.py`)
- [x] A container tab shows a 3 px container-color bar at the right of its row, or a short underline when pinned (`containers_check.py`)
- [ ] `Command::SetContainer(tab, container)` reopens the current URL without moving the tab. A site assignment takes precedence over a manual change

### Panel navigation and routing

- [ ] The navigation bar supports a single row with overflow, wrapping, a left or right vertical strip, and hidden mode. The picker also lists empty or explicitly hidden panels, and unload-only panels if `sidebar.hide_unloaded_panels` is enabled.
- [x] Overflow on either axis stays reachable in the picker. Drag panel buttons, static controls, spacers, delimiters, or the picker to set their mixed order. The order persists across restart (`panel_nav/plan.rs` and `panel_nav/order.rs`: layout unit tests; `panels_check.py`: vertical overflow and separator drags).
- [ ] The Add panel menu creates named Bookmarks or History panel instances. The default icons are the Sidebery Bookmark glyph and the clock, in the toolbar color. The lock, temporary, and skip settings are off by default. Name, icon, color, and these settings persist. Lock prevents a tab activation from switching views; a temporary auxiliary panel returns to the tabs view after the pointer leaves the sidebar. Tab and auxiliary panels can use a short text label or a local image instead of a preset icon. Local SVG icons can use the panel color.
- [x] A panel may route tabs by URL, container and tree depth, and route unmatched web pages to a chosen panel. Removing the destination clears that choice in live and converted panels; conversion or a failed removal preserves it (`panel_layout.rs`: `removing_a_panel_clears_excluded_destinations_in_live_and_converted_panels`, `removing_a_converted_panel_as_tabs_keeps_its_navigation_and_routes`). A rule that matches both URL and container takes priority over a rule that matches one; ties follow the configured sidebar panel order, including panels expanded at the `panels` item, then rule order within the panel. Prefix one rule with `off:` to disable it without deleting it. Automatic moves follow the active tab by default (`panel_layout.rs`: move-rule tests; `prefs.rs`: `routing_ties_follow_loaded_and_live_nav_layout`; `panels_check.py`: site route and address group move).
- [x] A destination panel that no longer exists does not take tabs (`panel_layout.rs`: excluded-tab test).
- [x] A panel can request a container override for a branch dropped on its button or among its rows. No override is the default. Reordering global pins keeps their original containers (`panels_check.py`: `check_row_drop_container`).
- [ ] The new-tab bar is visible after the tabs by default. Preferences can hide it or fix it at the bottom of the sidebar. Drag shortcuts to reorder them or drop a web tab on the bar to save its URL and container. Alternate click applies a shortcut to the selected tabs instead of opening a new tab.
- [x] A separator starts a row of wider shortcuts. The editor accepts native space-separated entries or a Sidebery JSON list of URL and container-name parts. An imported URL containing whitespace is shown in its parsed, percent-encoded form, so saving the editor keeps the same page (`panel_manager/shortcuts.rs`: parser tests, `sidebery_url_with_space_keeps_its_page_in_native_format`; `panels_check.py`: `check_shortcut_rows`).
- [x] A URL-only shortcut shows the site icon already seen on the same host in this window. It keeps its panel glyph until an icon is available. Drawing shortcuts does not request icons, share icons with other windows, or save new icon data. Shortcuts with a container retain their existing glyph, color, and action (`sidebar_icon_type_check.py`: `icons`).
- [ ] When `tabs.reopen_new_tab_in_container` is on, ordinary blank tabs start without a container, then use the panel container for their first HTTP(S) navigation. Middle-click and Ctrl-click links from a no-container opener also use the destination panel container for their initial GET. The setting is off by default. Explicitly chosen containers are not deferred. Related script-opened windows retain the opener's WebKit session.
- [ ] Navigation panel badges show unread changes and media state. Audio controls can mute, pause or resume top-document media, or select a tab. The global media control can also pause or resume playback.
- [x] An urgent tab badge marks its inactive owning panel. Include pinned tabs only when `tabs.pinned_position` is `panel`, not `top`, `left` or `right`. Hide the navigation mark while that panel is selected; remove it when its last urgent badge clears (`appearance_check.py`: `panel-urgent-pin-*`).

### Tab tree and drag and drop

The `tabs.rs` tests cover the tree model. `tree_check.py` and `sidebar_check.py` exercise the window on an isolated seat.

- [x] Placement supports new top-level tabs at the panel start, page-opened siblings after the opener's whole branch, and insertion as the last child (`tabs.rs`: `insert_placement_rules_keep_branch_order`)
- [x] By default Ctrl+T and a left-click on the new-tab button append top-level tabs. A middle-click on the button creates an active last child. A middle-click on a page link opens a background last child after existing children (`tree_check.py`: `ctrl_t`, `default_button_appends`, `middle_link`; `sidebar_check.py`: `middle_plus`).
- [ ] `about:config` offers separate placement for the new-tab button, other new tabs, page opens, and pinned openers. The active pinned tab has a separate start/end rule for each relative button or general placement.
- [x] An active global pin uses that rule even when owned by another panel. Panel-scoped pins only use it in their own panel (`settings/tab_settings.rs`: `relative_new_tabs_use_the_global_pin_fallback_across_panels`).
- [x] By default, closing a folded parent requires confirmation if it includes hidden tabs. Cancel preserves the branch; confirmation removes it. Closing an expanded parent lifts its child branches (`tree_check.py`: `folded_warning`; `sidebar_check.py`: `close_parents`).
- [x] Confirmed removal of a panel closes its tabs without a second warning (`panels_check.py`).
- [x] With the default loaded-only policy, switching to a panel of unopened restored tabs does not load its last tab. Selecting its row loads it (`session_check.py`).
- [x] The model supports all, folded-only, and no-child removal; first-child promotion; and any, hidden-only, and no-warning modes (`tabs.rs`: removal, promotion and warning tests).
- [x] With auto grouping enabled, closing an expanded parent can replace it with a named group that keeps its children (`tree_check.py`: `group_on_close`).
- [ ] Preferences can restrict auto grouping to root tabs or closes from a tab row.
- [x] When group-on-close is enabled, each eligible parent in a batch close leaves a group containing its surviving children (`tab_menu_check.py`: `group_batch_close`).
- [x] The default close successor prefers the next visible loaded tab in the same branch or panel. Closing an unpinned tab with the Next or Previous setting selects a visible unpinned tab in its panel, even an unloaded one, before any pinned tab (`tabs/closing.rs`: `closing_an_ordinary_tab_selects_a_pin_only_when_no_ordinary_tab_remains`). Stay-in-panel tries an unloaded tab before it leaves the panel. The backward scan treats folded descendants as a last resort, even when hidden tabs are allowed. When the local search fails, prefer the previous tabs panel's last loaded active tab over unrelated tabs. A switch from a tabs panel to named History or Bookmarks records the tabs panel that was left. Do not use that preference if it refers to the panel of the closing tab (`tabs.rs`: close-succession tests; `keys_check.py`: `panel_histories`).
- [x] Expanding a branch can fold peer branches and keep a configured number of recent branches open. Selecting a tab reveals its ancestors; optional settings expand a selected folded parent or reveal a new background child (`tabs.rs`: expansion tests; `tree_check.py`: `auto_fold_and_expand`, `background_expands_parent`).
- [x] The model defaults to unlimited depth. A configured limit applies to new tabs, branch moves, and tabs moved into a window (`tabs.rs`: `depth_limit_flattens_deep_children_on_insert_and_branch_move`; `window_state.rs`: `window_move_respects_destination_tree_depth`).
- [ ] Restoring a session and changing the tree depth in another window use the configured limit.
- [x] Flat mode shows every tab at depth zero without removing stored parent links or folds. Turning tree mode back on restores those branches (`tabs.rs`: `flat_mode_shows_folded_descendants_and_restores_their_branch`; `tab_menu_check.py`: `flat_toggle`).
- [ ] A preference hides level marks without changing indentation.
- [x] Switching panels restores a loaded tab by default. If the remembered tab is unloaded, scan all regular tabs in the panel, including folded descendants. If the panel has no loaded tab, keep the current page active (`command_targets_check.py`: `panel_switch_loaded_only`, `panel_switch_loaded_folded_child`).
- [ ] The user can include unloaded tabs or switch the visible panel without changing the current page.
- [x] A sticky ancestor remains visible when the active descendant and its ancestors scroll out of view. Selecting the sticky row activates the ancestor (`tree_check.py`: `sticky_ancestor`).
- [x] The list reveals new tabs by default (`tree_check.py`: `sticky_ancestor` adds enough tabs to overflow the list).
- [ ] The user can keep an off-screen active tab visible, limit the number of sticky ancestors, or arrange them in a row.
- [x] Folding hides descendants; rows report depth and descendant count (`tabs.rs`: `rows_hide_folded_descendants_and_report_branch_lengths`)
- [x] Moving a tab's last child alone to another panel clears the empty branch's fold; moving one of several children preserves the fold (`tabs.rs`: `moving_last_child_to_another_panel_does_not_hide_future_children`).
- [x] Pinning outdents children and removes the pinned tab from the tree; unpinning places it at the panel start. Pinning clears the tab's fold, so children opened after unpinning are visible (`tabs.rs`: `pinning_outdents_children_and_unpinning_starts_panel`; `tabs/pinned.rs`: `pinning_a_folded_parent_does_not_hide_its_later_children`)
- [x] Branch moves support before, inside and after positions, and moving to another panel while preserving descendants (`tabs.rs`: `move_branch_before_inside_after_and_across_panels`)
- [x] Drop targets resolve tree depth, sibling/child positions and panel end, including the gap before a first child (`tabs.rs`: `drop_target_resolves_first_child_sibling_outdent_end_and_inside`, `drop_before_a_row_uses_the_gap_above_it`)
- [x] Dragging into a row nests the tab; dragging out or above another row outdents or reorders it. Dropping a single tab on another panel button removes it from the source, appends it to the destination and updates its count (`sidebar_check.py`: `dragging`, `move_panel`)
- [x] Drag hover activates the tab from its body and toggles its branch from the indent-side drop region by default. Both delays are 750 ms. The configured modifier skips its own delay, and releasing it does not repeat the branch toggle (`tree_check.py`: `drag_hover`, `drag_modifier`; `tab_drag.rs`: modifier delay test).
- [x] Dropping on a panel button moves the whole branch to the destination's end by default, or to its start by preference (`tabs.rs`: `dropping_on_a_panel_uses_its_requested_edge_and_preserves_the_branch`; `tree_check.py`: `panel_drop_start`).
- [x] Hover over a hidden-panels button to reveal its drop targets. Hover over a visible panel button to switch panels. It does not move the branch until the pointer releases over a drop target (`tree_check.py`: `hover_switches_panel`, `hidden_panel_drop`).
- [x] Hover over a bookmarks panel button or the linked bookmarks launcher to open the associated folder during a drag (`window_drag_check.py`: `linked-hover`).
- [x] A tab drag released outside the source window tears off the branch into a new window after the configured minimum delay (350 ms by default). Ctrl-release copies instead of moving. Data mode does not tear off the branch (`window_drag_check.py`: `outside-win`, `outside-copy`, `handoff-probe`).
- [ ] Move tabs and bookmarks by dragging onto another already-open browser window. In the private Niri seat, a stationary release reaches only the source window (`window_drag_check.py`: `handoff-probe`). This is distinct from a working tear-off into a new window.
- By request, external web-link/text drops into the sidebar and dragging a tab out to another app as a URL are not required.

### Tab menu and selection

- [x] Ctrl+click toggles selection without activating a tab. Shift+click selects the visible range in the same panel or pinned grid. A plain tab click or Escape clears the selection (`tab_menu_check.py`: `rows`; `tabs.rs`: selection tests).
- [x] A right-button release on a tab or pinned tile opens a window-clamped menu at the pointer. Opening and dismissing the menu does not activate or move tabs. Escape and outside mouse-down dismiss the menu without running an action (`tab_menu_check.py`: `rows`, `unload`; `tab_menu.rs`: clamp test).
- [x] When opened on a selected row, actions apply to the selection in display order. Otherwise they apply only to the clicked tab. Copy writes one URL or visible title per line. Inline editing retains a custom title across page navigation; an empty title clears the override (`tab_menu_check.py`: `rows`; `tabs.rs`: menu target test).
- [x] Pin and unpin use the same placement as drag and drop. Duplicate opens a copy next to its original in the same session. Undo close restores the closed URL, panel, position, and session (`tab_menu_check.py`: `rows`, `unload`, `shortcuts`; `tabs.rs`: pinning and undo tests).
- [x] Move to Panel changes panel membership without changing the container. The default Sort submenu offers regular and recursive sorts by title, URL or access time in either direction. Each sibling set moves together to its first selected position without splitting subtrees (`tab_menu/sorting.rs`: `noncontiguous_selection_sorts_together_at_its_first_branch`). Group proposes a name from the selected pages and creates an `about:group` parent without activating it. The page lists its children when selected (`tab_group/title.rs`: title test; `tab_menu_check.py`: `tree`). Flatten lifts descendants to the branch root's depth (`tab_menu_check.py`: `tree`; `tabs.rs`: sort and flatten tests).
- [x] Tab sorting uses numeric title ordering in the desktop locale. URL sorting compares domain parts from right to left, then compares paths with numeric ordering (`tab_menu/sorting.rs`: locale and URL order tests).
- [x] A tree sort includes folded descendants. Sorting one branch does not reorder other roots (`tab_menu/sorting.rs`: folded-descendant sort test).
- [ ] Alt-click on **Sort** uses the same recursive mode as **Sort tree**. Tab shortcuts and **Sort all** use the same comparators; **Sort all** includes all regular tabs on the panel.
- [x] Undo in either context menu restores one closed tab. Restore includes the saved Back and Forward entries and the current history position. The close notice and Ctrl+Shift+T restore the most recent close batch (`tab_menu_check.py`: `unload`, `undo_history`, `panel`; `appearance_check.py`: `notices`).
- [x] A closed tab whose container was removed reopens without a container and without its saved history (`closed_tabs.rs`). A title that the user gave also returns.
- [ ] The pinned bar can appear above the tab list, inside a panel, or in a left or right column. Top and per-panel pins can show titles as a list. When enabled, tabs opened by a pinned tab are placed in a group linked to that opener in the current window.
- [x] Dragging a selected tab carries the other selected branches in display order. The drag preview shows the tab count and indents descendants (`tab_menu_check.py`: `selected_drag`).
- [ ] Dropping into one of the dragged branches leaves the order unchanged.
- [x] Releasing a dragged tab over the source window's page tears the branch off into a new window after at least 350 ms by default. A short drag does not open a new window (`tab_menu_check.py`: `tear_off`).
- [x] Dropping a tab on either side of a pinned tile inserts it there. A pinned tab can change slots. Pinning a parent leaves its unpinned descendants in the regular list (`tab_menu_check.py`: `pinned_slots`; `tabs/pinned.rs`: positional pin drop test).
- [x] The right button on a tab's close control closes the full branch instead of opening the tab menu (`tab_menu_check.py`: `branch_close`).
- [ ] Right-click branch close applies the configured multi-tab warning policy.
- [x] **Edit menu layout** opens a visual editor for the tab or tabs-panel menu. It can reorder and disable actions, restore disabled actions, add separators, and create or rename submenus. Save applies the draft. Reset reloads the default layout (`config_menu_editor.rs`: `editing_a_menu_groups_reorders_disables_and_restores_actions`).
- [ ] Hide unavailable context-menu entries and icons by preference. Container names and patterns can hide destinations without deleting their containers.
- [x] When **Reopen in** is available, it omits the first selected tab's current container. Site settings opens for the first selected HTTP(S) tab, not the row under the pointer, when the menu opens on a selection (`menu_parity_check.py`).
- [ ] In a normal window, if the selection contains web tabs and site rules require a container for every selected web tab, disable the entire **Reopen in** parent, including access to its window destinations. If at least one selected web tab is free to change container, keep the submenu available with its usual destinations. Internal tabs do not count as web tabs for this decision. Selections of only internal tabs and selections in private windows retain their existing window-only submenu. Site assignments still take precedence over manual container requests in the engine.
- [x] Open copy in container is available through the tab menu editor and is off by default. Omit the first selected tab’s container from the destinations (`tab_menu_check.py`: `copy_in_container`). Open copy in window is also off by default and available in the editor.
- [x] Move to lists the window destinations, a separator, then the individual panels and New panel. Panel destinations include panel-local pins, which stay pinned, but not global pins. The tab menu shows the current container before its actions, without requiring a hover. Unassigned web tabs show **No container** and selections spanning identities show **Mixed containers**. Named destinations in **Reopen in** use the configured identity icon and color when menu icons are enabled. Reopen in separates the window rows from the container rows. By request, default tab menus omit Set color, Group, Flatten, and Copy title(s). These actions remain available in the menu editor, and stored custom layouts keep their choices. Site settings follows Edit title and a separator, before Close (`menu_parity_check.py`: default tab menus and panel pins).
- [x] The tabs-panel menu orders Panel settings, Hide panel, and Remove panel together, without separators (`menu_parity_check.py`: panel settings).
- [x] Panel settings opens a separate window for that panel without changing the active tab. The optional Settings in sidebar item opens the inline editor. Alt-click exchanges the two destinations (`menu_parity_check.py`: native window save and cancel, and inline open).
- [x] A pin in the top or panel title list supports the same title editing as a regular tab. Audio badges on pinned tiles support mute and pause or resume (`tab_menu_check.py`: `pinned_title`; `appearance_check.py`: `pinned-media`).
- [x] The tab menu can add named copy templates, paste tabs, and clear cookies for the registrable domain in the tab's current session (`tab_menu_check.py`: `custom_layout`).
- [ ] Clear cookies uses the saved address, so it also works for a tab that did not load after a start.
- [x] Both tab menus can add Paste tabs. They accept indented headings with bare, HTML, and Markdown links, including non-HTTP schemes. Omit empty headings and treat one plain-text item as a search (`tab_menu/paste.rs`: clipboard tests).
- [x] Pasted HTML links decode character references such as `&amp;` in the address and title. A pasted Markdown bookmark keeps parentheses in its address (`html_references.rs`, `bookmark_menu/clipboard.rs`).
- [ ] The tab menu can add Unload other tabs, Close duplicates, Close descendants, Close branch, Close tabs above, Close tabs below and Close other tabs.
- [x] **Reopen with Osso engine**, in the tab menu and the page menu of an HTTP(S) tab, loads the address in the experimental [Osso engine](../wiki/systems/engine.md#osso-engine-tabs). The tab gets an orange **O**, and empty storage that is separate from WebKit and ends with the tab. Address, title, back and forward work. **Reopen with WebKit** returns the tab to its WebKit storage and history. WebKit stays the default (`osso_engine_check.py`).
- [x] An uncancelled right-click in the active Osso page opens Browser's menu at the pointer. The menu offers Back, Forward, Reload, and **Reopen with WebKit**. Back and Forward are disabled when the tab cannot go in that direction (`osso_engine_check.py`: `return_to_webkit_from_page_menu`; `tab_menu/page.rs`: `osso_page_menu_disables_unavailable_history_actions`).
- [x] Osso uses the same default and per-host zoom as WebKit. Zoom changes page layout and input coordinates, not the physical page area. `BROWSER_SEAT_TEXT_SCALE=1.35 python3 -B scripts/site_zoom_check.py OUT --osso --binary BROWSER` measured a 100 CSS px marker at 135 px in both engines, 162 px after zoom in Osso, 135 px on another host and 162 px on return.
- [x] When the Osso engine stops, only its tab stops. Reload starts it again (`osso_engine_check.py`: `survive_a_crash`).
- [x] A tab of the Osso engine keeps its page when it moves to another window. Closing the last tab of that engine ends its process (`osso_engine_check.py`: `move_to_a_new_window`; `osso_windows_check.py`: `outlive_the_first_window`). Moving a background child to an occupied window must leave its opener interactive and the destination's selected tab unchanged (`osso_windows_check.py --move`).
- [x] A window that an Osso page opens after a click is a new tab beside its opener, in the same engine. The page or the user can close it. It stays when the user closes the first tab (`osso_windows_check.py`).
- [x] `alert`, `confirm` and `prompt` of an Osso page show the dialog of Browser. Copy and paste with the keys work between Osso pages and other programs (`osso_windows_check.py`: `answer_a_dialog`, `use_the_clipboard`).
- [ ] Two windows of one Osso engine that are in two Browser windows show pictures at the same time. Now only the one that became visible last changes.
- [x] Reopen in can create a named container and reopen the tab in that container (`tab_menu_check.py`: `containers`).
- [x] Duplicate copies the tab's WebKit Back and Forward entries (`tab_menu_check.py`: `undo_history`).
- [ ] Duplicate retains the copied branch's folded state.
- [ ] Creating a group asks for a title by default. Cancel leaves the tree unchanged; Create groups the selected branches. The **Don't ask again** option applies after Create. Group pages use a grid by default and offer a list layout (`tab_menu_check.py`: `tree`).
- [x] Bulk reload limits simultaneous reloads to the configured number, five by default. Waiting tabs show a pending mark. If the operation queues tabs, a notice displays progress and can stop pending reloads without interrupting those already started (`tab_menu_check.py`: `reload_limit`; `tab_reload.rs`: reload slot test).
- [x] Apply the first tab metadata update immediately. Buffer later updates until the original 150 ms deadline (configurable), then apply the latest value for each tab and field (`tab_menu_check.py`: `metadata_batch`).
- [x] Bulk reload includes folded descendants; an expanded target reloads only itself (`tab_reload.rs`: `bulk_reload_includes_folded_descendants_but_not_expanded_children`).
- [x] Moving the active tab leaves the current panel visible by default (`tab_menu_check.py`: `move_active`).
- [ ] Activation can switch the sidebar to a tab's panel and reveal the row immediately, on pointer exit, or not at all. Relative wheel activation can be rate-limited without delaying a direct tab click.
- [ ] When added to the navigation bar, Collapse and Expand control the shown tab branches or bookmark folders. Neither button is in the default nav layout.
- [ ] Tab title, icon and audio updates coalesce for 150 ms by default. A delay of zero applies them immediately. Navigation and reload progress do not wait for the metadata delay.
- [x] Set color marks a tab row (`tab_menu_check.py`: `rows`).
- [ ] Set color marks a pinned tile; the seat probe checks the regular row mark only.
- [ ] An animation of opacity, color-only filters, or both on a composited leaf layer fully outside the viewport must not drive continuous rendering on an otherwise unchanged page. Preserve animation events and resume rendering on scroll into view.
- [x] WebKit can throttle DOM timers in a loaded ordinary tab when it is in the background and WebKit treats it as visually idle (`scripts/hidden_tab_timer_check.py`). Selecting the tab removes the background condition. A loaded `browser-cli` tab stays visible to WebKit while in the background for automation. Timer throttling does not unload the page or change the auto-sleep policy.
- [x] **Keep loaded** in a tab’s right-click menu wakes the tab without selecting it, excludes it from idle sleep and unload actions, and loads it in the background when the session is restored. **Allow unloading** turns this off. This is per tab, not per site, and does not require pinning. Private tabs are not saved to disk (`scripts/keep_loaded_check.py`).
- [x] Unload dims the title and favicon but keeps the row or tile. If the active tab is targeted, a visible successor activates first; the last available tab stays active. Selecting a discarded tab creates a new view in its session, requests the page again, and restores back/forward history (`tab_menu_check.py`: `unload`, `audio`).
- [x] Pin protection can prevent bulk unload and can also prevent explicit Unload. By default, pinned tabs are not protected (`tab_lifecycle.rs`: pin protection test; `tab_menu_check.py`: `unload`).
- [x] Folded-branch unload is off by default. When enabled, it unloads inactive descendants after the configured delay (`tab_menu_check.py`: `folded_unload`; `tab_lifecycle.rs`: delay unit test).
- [x] `tabs.auto_sleep_minutes` is an editable integer in minutes, defaults to 5, and is disabled by 0. A changed timeout applies to existing background ages. The deadline is inclusive; temporary protections do not reset background age (`tab_idle_sleep.rs`: preference, deadline, disable and reselection tests).
- [x] Each `browser-cli` command on a background tab restarts its interval, and so does waking it, so a tab in use does not sleep. `list` does not count as use (`agent_tab_sleep_check.py`).
- [x] The sleep eligibility policy excludes active, pinned, audio-playing (including muted audio), capturing, browser-native and already unloaded tabs. Loading does not protect a tab: a page whose load never finishes (one stalled resource) still sleeps at its deadline (`tab_idle_sleep.rs`: eligibility test; `agent_tab_sleep_check.py`: a browser-cli tab with a resource that never answers sleeps after `tabs.auto_sleep_minutes = 1`).
- [ ] The monotonic interval starts when a tab leaves the foreground in its own window, or when a tab is opened in the background. Selecting it clears the interval. A move preserves background age unless the tab becomes active; a foreground tab moved into the background starts its interval at the move. Apply preference changes in all windows. Never sleep the active tab of any window.
- [ ] Protect active or muted camera, microphone and display capture. Check live WebKit state before unloading. Sleeping uses ordinary unload and wake behavior. Idle ages are not saved across restart.
- [ ] Auto-sleep schedules the next eligible deadline, not a periodic scan or a timer per tab.
- **Limitation:** WebKit provides no safe general signal for unsaved page work; auto-sleep cannot guarantee preservation of unsaved forms or media playback that WebKit does not report as audio or capture.
- [ ] Expanding a branch cancels a pending unload for its descendants.
- [x] Ctrl+W closes the active tab. Ctrl+Shift+T reopens the most recent closed tab. Ctrl+Tab / Ctrl+Shift+Tab and Ctrl+PgDn / Ctrl+PgUp cycle in visible order. Ctrl+1 through Ctrl+8 select the corresponding visible tab; Ctrl+9 selects the last. Shortcuts work when a web page has focus (`tab_menu_check.py`: `shortcuts`; `tabs.rs`: keyboard navigation test).
- [x] A panel context menu can undo a close, mute audible tabs, reload or unload tabs, sort, select all tabs, collapse inactive branches, close duplicate URLs, and close tabs. Hide panel removes its nav button without closing its tabs; the overflow list can show it again (`tab_menu_check.py`: `panel`, `audio`).
- [x] Add to bookmarks saves the selected tabs in display order and prompts for a folder by default (`tab_menu_check.py`: `bookmark-selection`). It retains nested tab structure unless disabled (`bookmarks/operations.rs`: round-trip test).
- [x] When container destinations are available in **Reopen in**, it lists eligible named containers and No container. For a tab free to change container, it reloads the same tab in the chosen session without moving it, including when the tab is unloaded (`tab_menu_check.py`: `containers`).
- [ ] **Reopen in → New container** uses the container editor. Saving reopens the selected tabs in the new container; cancel leaves the tabs unchanged. Site assignments take priority over a manual destination.
- [x] The context menu width and row pitch follow the GNOME text scale (`tab_menu_check.py`: `scale` at 1.0 and 1.35).
- Move to another window is not available from this menu. The built-in panels cannot be created or removed.

### Page-opened tabs and tab state

- [x] `target=_blank` and `window.open()` emit one foreground open event each; middle-click and Ctrl-click on plain links emit one background open event each without navigating the opener (`links_check.py`)
- [x] **Open Link in New Tab** in the page menu opens a background tab, like a middle-click, and leaves the opener unchanged (`links_check.py`). The menu names the same action for an image, frame, video or audio file **in New Tab** (`page_context_menu.rs`: `a_new_window_row_says_new_tab_and_opens_a_web_link_in_the_background`).
- [x] Plain link clicks navigate the opener without opening a tab; `window.close()` emits a close request (`links_check.py`)
- [ ] Page-opened tabs inherit the opener's session, get IDs from the same allocation sequence as UI-created tabs and display only after the UI attaches their surfaces
- [ ] The UI activates foreground opens, leaves background opens inactive and handles page-requested closes
- [x] The WebKit page icon reaches the engine as a present favicon event for the 32 px fixture (`links_check.py`: "WebKit favicon bytes are premultiplied BGRA; PNG conversion handles alpha"; `engine.rs`: `favicon_png_unpremultiplies_and_skips_row_padding`)
- [ ] The engine selects the favicon nearest 32 px and restores it after back/forward cache navigation
- [x] The engine supplies audio and mute state; the sidebar shows a badge during playback, toggles mute and removes the badge when playback stops (`audio_check.py`: `fixture-ready`, `playback-loud-badge`, `mute`, `unmute`, `stop-removes-badge`)
- [ ] The engine supplies loading state and the sidebar shows its loading indicator

### Session restore

- [x] `session.restore` defaults to on. Turning it off in `about:config` skips reading and writing the session without deleting the last saved session (`session_check.py`: restore and disabled profiles).
- [x] If an already loaded page loses its WebKit process, replace its frozen content with a “Page stopped” message and a Reload button. Do not reload automatically. The address bar still lets the user copy the full URL, including its fragment, or navigate elsewhere without reloading the stopped document. If a background page stops, the foreground page remains visible and scrollable without reselecting its tab. Retain the stopped page’s URL and title in the saved session. For tabs outside the Agent panel, also retain navigation history. After a normal close and restart, the restored page scrolls; outside the Agent panel, Back opens the preceding document. Manual reload also restores scrolling without a restart (`test_page_process_exit.py`).
- [x] Open windows are saved to the SQLite database `$XDG_DATA_HOME/browser/session.sqlite` about 0.25 seconds after the last change and on normal quit. Each save is one WAL transaction (`synchronous=FULL`) that writes only changed tab, panel and window rows. An abrupt exit keeps the last committed session (`session/database_tests.rs`; `session_check.py --case crash` kills the browser and restores both tabs).
- [x] A database that cannot be opened, fails `quick_check`, or has a newer schema is moved aside as `session.sqlite.corrupt-<unix seconds>` with its WAL, the error is logged, and the browser starts with a new session. It never overwrites the unreadable file (`an_unreadable_database_is_moved_aside_and_never_overwritten`, `a_newer_schema_is_moved_aside_instead_of_rewritten`).
- [x] When no database exists, import `session.json` from earlier versions once and rename it to `session.json.imported`. An unreadable `session.json` is logged and left unchanged (`a_legacy_json_session_is_imported_once`, `an_unreadable_legacy_session_is_left_unchanged`). If the rename fails, log it and keep the imported session (`database_tests.rs`).
- [x] The restored window keeps stable panel IDs, the active panel and tab, each panel's last active tab, and tab order, parents, folds, pins, containers, custom titles and colors, URLs, titles and cached favicons (`session_check.py`: three-panel restart; `session_nodes.rs`: restored preorder and nested folds).
- [x] The active tab in each restored window creates a WebView at startup. Tabs explicitly marked **Keep loaded** also load in the background without becoming active. Other tabs show their saved labels and icons without visiting their URLs until activation. When activated, restored tabs outside the Agent panel recover their Back and Forward history (`session_check.py`: startup request counts, one view with 4,000 tabs, Back and Forward; `scripts/keep_loaded_check.py`: marked and unmarked tabs across restarts).
- [x] A 4,000-tab session shows its first frame within two seconds in the private test seat. The sidebar creates only the visible rows and a small buffer while scrolling (`session_check.py`: startup and wheel-to-painted-frame timing).

### Address bar and search

- [ ] The toolbar has outline navigation icons, a rounded dark address field with matching shield/lock icons, a highlighted host and no Go button
- [x] Back and forward controls reflect navigation availability; buttons and Alt+Left/Right navigate history, and reload refreshes the active page (`toolbar_check.py`: `fresh-tab-buttons-disabled`, `two-pages-enable-back`, `back-button-enables-forward`, `forward-button`, `alt-left`, `alt-right`, `reload-button`)
- [x] `Ctrl+Shift+R` and `Ctrl+F5` reload only the active page, bypassing its HTTP cache without clearing site data. `Ctrl+R` and `F5` remain ordinary reloads (`scripts/hard_reload_check.py`).
- [x] Reload becomes Stop while the active page loads. Stop cancels the load. Reload returns when the load stops or finishes (`toolbar_check.py`: `reload-icon-becomes-stop`).
- [x] The address follows the active tab URL; Enter loads the typed target (`smoke.py`: "clicking a link navigates and updates the URL bar", "clicking a tab row switches page and URL"; `toolbar_check.py`: `https-default`)
- [x] Ctrl+L focuses the address after switching from `about:config` to a web tab (`config_check.py`: `ctrl-l-focuses-address-after-tab-switch`)
- [x] A shortcut followed by a space searches its engine: `b` Brave, `g` Google, `y` YouTube, `a` Amazon, `d` DuckDuckGo, `w` Wikipedia. A standalone shortcut is ordinary text; unprefixed search uses Brave by default and respects the selected default engine (`settings.rs` tests: `shortcut_prefix_selects_engine_and_strips_prefix`, `unknown_prefix_uses_default_engine_with_whole_query`, `single_word_is_never_a_shortcut`, `address_bar_searches_with_shortcuts_and_loads_urls`)
- [x] With no search shortcut, tested explicit URL forms (`scheme://`, `about:`, and `data:`) open directly. A dotted hostname such as `tasks.localdomain`, an IPv4 address, a bracketed IPv6 address such as `[::1]`, or `localhost` uses HTTPS by default. The `localhost` name is case-insensitive; path case is preserved. A port and path are optional: `[::1]:8443/catalog` opens as `https://[::1]:8443/catalog`. Other text searches. Typing `data:text/plain,hello` must open that URL without sending it to a search engine (`settings.rs`: `urls_get_https_unless_they_have_a_scheme`, `address_bar_searches_with_shortcuts_and_loads_urls`, `data_addresses_without_slashes_load_without_a_search`; `toolbar_check.py`: `data-address`).
- [ ] Recognize other explicit URL schemes without `//`. Their navigation and external-handler behavior is not verified by these tests.
- [x] For a matching host prefix, autofill ranks hosts by the total score of their pages. Within the winning host it ranks each scheme and port by the same total, not by its single highest-scoring page. Distinct IPv6 addresses count as separate hosts (`history.rs`: `autofill_ranks_origins_by_all_their_pages`, `autofill_counts_each_ipv6_host_separately_across_ports`).
- [x] The address field offers history suggestions with Up/Down selection, Enter to open and Escape to revert the address (`toolbar_check.py`: `history-alpha-suggestion`, `history-beta-suggestion`, `history-down-enter`, `history-up-enter`, `escape-reverts-address`)
- [x] When the typed text starts a visited host, the field shows the rest of the autofilled address after it, selected. Typing replaces the completion, and Enter opens the completed address. Backspace removes the completion; Enter then takes the text as typed, and the site is the second row. Escape removes the completion (`toolbar.rs`: `autofilled_origin_completes_the_typed_text_and_comes_first`, `deleted_text_is_not_completed_and_enter_takes_it_as_typed`; `toolbar_check.py`: `host-completes-in-field`, `typing-replaces-completion`, `backspace-rejects-completion`).
- [x] When Up or Down selects a page row, the field shows that page's address. If the address continues the typed text, the added part is highlighted; otherwise the address replaces the text. A search, `Go to` or panel row shows the typed text again, and so does Escape (`toolbar.rs`: `selected_page_completes_the_typed_text_or_replaces_it`; `toolbar_check.py`: `completion-follows-selection`, `selected-page-replaces-text`).
- [x] A visited page takes one compact row: its title above its address, both at full width, without section headings. Visited rows show the favicon of their page; a page without a cached favicon shows the latest favicon of its host, or a clock or globe if there is none (`toolbar_check.py`: `suggestion-favicons`; `site_icons.rs`). The history panel uses the same rule.
- [x] Shortcut and default search navigate to the resolved engine (`toolbar_check.py`: `amazon-shortcut`, `google-shortcut`, `brave-default`)
- [x] Search suggestions name the resolved engine, including a changed default (`config_check.py`: `plain-query-suggests-google`, `plain-query-navigates-to-google`; `smoke.py`: "address suggestions name the engine for the y prefix", "an unprefixed query uses the default engine (Brave)")
- [x] Typed-target suggestions use `Go to <url>` for navigation or `<Engine> search: <query>` for search, and resolve to the same target as direct entry (`toolbar.rs`: `typed_navigation_matches_the_address_resolver`)
- [x] Setting `history.suggestions` to `0` disables both host autofill and matching history pages. The typed search or navigation target stays available (`history.rs`: `zero_suggestions_disables_origin_autofill_and_page_matches`).
- [x] A positive `history.suggestions` limit caps matching page rows, not the typed target. With three matching pages and a limit of two, the address bar shows the typed target and two history pages (`history_check.py`).

- [x] An address query beginning with `=` offers Move tab to panel and Switch to panel suggestions for tab panels. Both actions are enabled by default with empty prefixes. `about:config` can disable either action or give it a preferred prefix. Switch changes the visible panel; Move moves only the active tab, leaves its descendants in the source panel, and shows the destination panel (`panel_commands.rs`, `tabs.rs`, `search_check.py`).
- [x] An `=` query can reopen the active web tab in another container or move it into an existing tab group. Both commands start enabled with empty prefixes and have separate toggles and prefixes (`panel_commands.rs`: target tests; `toolbar_check.py`: `reopen-container-keeps-tab-id` checks the original tab ID, destination container, and a fresh rendered page; `panels_check.py`: site route and address group move).
- [x] Enter on an unmatched `=` command does not navigate or send the text to a search engine. A subsequent address still opens (`toolbar_check.py`: `unmatched-command-does-not-navigate`).

### Site connection information

- [x] Open a native popup by click, Enter or Space. Show a visible focus ring. Escape closes the popup and restores focus to the button when it was opened by keyboard.
- [ ] Expose the button's name, “Site information”, and its expanded state to assistive technology. The private seat does not run a screen reader.
- [x] Show the committed main page's hostname and WebKit's certificate result. Show the subject, issuer and validity dates when available. Distinguish HTTP, internal pages, missing information and a rejected certificate. Keep WebKit's normal certificate rejection; the local TLS error page is specified above.
- [x] Clear old connection information when a new navigation starts. After a redirect, show the final destination's information. Close the popup on tab switch and show only the selected tab's information when it reopens. Edits to the address field must not change the connection result.

`scripts/site_connection_check.py` checks these behaviors in a loopback-only private seat. The test trust root is visible only inside that test's mount namespace.

### Find in page

- [x] Ctrl+F opens a bar above the page and finds the typed text in it, including parts of words, without regard to case. The bar shows the number of matches or `No matches` (`find_check.py`). A change of the text clears the earlier number.
- [x] Enter and Ctrl+G go to the next match, Shift+Enter to the previous one, and the page scrolls to it. The search continues at the other end of the page (`find_check.py`).
- [x] Escape closes the bar (`find_check.py`).
- [ ] F3 and Shift+F3 also step through the matches. A new page load or another tab closes the bar. Browser's own pages have no find bar.

### Sidebar search

- [x] Ctrl+Shift+F opens and focuses the dynamic sidebar search bar; Escape clears it. `search.bar_mode` defaults to `dynamic`; `static` always shows the bar and `none` disables it (`search_check.py`).
- [x] The bar applies `search.input_timeout` (300 ms by default; 0 for immediate results) and filters by title or URL without navigation. Tab matches are highlighted and counted; other rows are hidden except ancestors. Matching descendants under a folded parent are visible without altering the fold (`sidebar_search/tests.rs`, `search_check.py`).
- [x] Down and Up select results in display order without wrapping; Enter activates the selection or first result. Tab activation ends search unless `search.tab_switch` is enabled (`sidebar_search/tests.rs`, `search_check.py`).
- [ ] When no tab in the current panel matches, Enter can switch to another tab panel with matches.
- [x] A `. name` query previews the first panel whose name contains the text, without filtering that panel or activating its page. Escape restores the original sidebar view; Enter confirms the preview. `search.panel_switch` controls query retention on manual switches and defaults to `same_type` (`sidebar_search/tests.rs`, `search_check.py`).
- [x] In Bookmarks and History, the same bar filters by title or URL. Enter opens the selected link or visit in a new tab. Configurable alternate-panel shortcuts start unset and temporarily show Bookmarks or History without ending the search (`sidebar_search/tests.rs`, `search_check.py`, `history_check.py`).
- [x] Ctrl+Shift+A selects the matching tab rows, not the ancestors kept for context. Shift+F10 opens the tab result menu. Its actions clear search unless `search.menu_trigger` is enabled, which is off by default (`search_check.py`).
- [ ] The context-menu key opens the tab or bookmark result menu. Shift+F10 also opens the bookmark result menu, whose actions follow `search.menu_trigger`.
- [x] History search includes all matching visits in a 205,000-visit import and can jump to the last result (`history_search_scale_check.py`).

### Recently closed

- [x] The hidden-panels menu opens Recently closed by default. The list displays titles, close times and available favicons (`recent_check.py`).
- [x] Recently closed timestamps use the sidebar font size, with the same proportional scale as History timestamps (`sidebar_icon_type_check.py`: `timestamps`).
- [x] Click restores a tab. The Branch button restores a closed subtree with its original panel, sibling order, container and fold state (`closed_tabs.rs`, `recent_check.py`).
- [x] Drag a closed branch onto another tab panel. The restore retains nesting, folds and containers (`recent_check.py`).
- [x] The tab menu, Ctrl+Shift+T, Recently closed, and multi-close notifications consume records from the same per-window store. Menu Undo restores one tab from the newest remaining operation. Ctrl+Shift+T restores the remaining operation as a group. A notification restores only its own still-closed tabs (`recent_check.py`, `appearance_check.py`: `notices`).
- [ ] `sidebar.subpanel_recently_closed` can hide the entry. Middle-click and Ctrl-click restore without activation; Shift-click restores a branch.

### History

- [x] The JSONL store persists visits and title changes, skips malformed lines, merges only consecutive visits to the same URL within 30 seconds, and restores history after restart (`history.rs`: `record_load_round_trip`, `malformed_line_is_skipped_and_logged`, `merges_only_consecutive_visits_within_thirty_seconds`, `title_update_survives_reload`).
- [x] If the last JSONL line lacks a newline, the next visit survives restart whether that line is valid or truncated, including a truncated UTF-8 character. Earlier valid visits survive in both cases (`history.rs`: `append_after_unterminated_history_line_survives_reopen`, `history_recovers_after_a_title_is_truncated_inside_a_utf8_character`).
- [x] If the clock moves backward, a title change stays with the visit for that URL with the latest timestamp, before and after restart (`history.rs`: `title_update_after_clock_rollback_stays_on_the_same_visit_after_reopen`).
- [x] The store supports day groups with supplied time-zone offsets, case-insensitive title/URL filtering, suggestions ranked using the total visit count and the ages of the ten newest visits (regardless of file order), and clearing both memory and disk (`history.rs`: `groups_days_with_fixed_offset_and_labels`, `filter_matches_title_and_url_case_insensitively`, `suggestions_rank_by_count_then_recency`, `clearing_history_resets_search_and_does_not_reuse_active_deletion_ids`)
- [x] Page visits and final titles persist in `$XDG_DATA_HOME/browser/history.jsonl` (default `~/.local/share/browser/history.jsonl`) when history is enabled; disabled history records no visits (`history_check.py`: `exactly three visits have their final titles in history.jsonl`, `same profile restores history after browser restart`, `history remains empty in disabled profile`)
- [x] Title changes update visits and repeated visits retain their titles in the open panel (`history_check.py`: `title change after load appends an update`, `both Birch visits retain their titles in the open history panel`)
- [x] The history panel groups and displays visit titles and local times (`history_check.py`: `clock panel lists three visits under Today with local HH:MM`; `history_panel.rs`: `formats_visit_times_across_spring_dst_transition`)
- [ ] The integrated history panel shows newest-first, collapsible day groups with URLs, and groups visits across daylight-saving boundaries
- [x] Search filters panel visits and clearing the filter restores them. By default left-click opens in the current tab and middle-click opens a new background tab. Closing History returns focus to the current page (`history_check.py`).
- [x] The sidebar footer shows Recently closed, History, and Bookmarks once each by default, in that order. No default copy appears in the top navigation or hidden-panels picker (`panel_nav/plan.rs`, `sidebar_footer_check.py`).
- [x] The Recently closed and History footer buttons open one overlay at a time and can return to the same tab panel. The footer stays available from Bookmarks and History views. Undo notices appear above the footer so each launcher remains clickable (`sidebar_footer_check.py`, `bookmarks_check.py`, `recent_check.py`).
- [x] An explicit `bookmarks`, `history`, or `recently_closed` navigation item replaces its footer button. It follows the configured nav mode and overflow. The picker still lists hidden panels. `sidebar.history_subpanel` no longer adds a separate History copy (`panel_nav/plan.rs`).
- [x] Click a day header to toggle that day; Alt-click applies its new state to all loaded days. Scrolling to the bottom adds the next batch of visits (`history_panel.rs`, `recent_check.py`).
- [x] In browsing mode, consecutive visits with the same title in one day can expand from a single row. The tooltip shows the title and URL; the row shows the favicon when available. Click the favicon to filter to the exact host (`recent_check.py`).
- [x] Ctrl-click selects visits. Drag a selection to a tab panel or a tab-tree position to open background tabs (`recent_check.py`).
- [x] With multiple visits selected, the History menu’s Open action opens one new active tab for the first selected visit in list order, not click order (`recent_check.py`: `check_open_selection`).
- [x] The History menu shows action icons by default. Turn off `menu.show_icons` to remove both the icons and their gutters (`menu_parity_check.py`: History menu labels).
- [x] Delete sites keeps the active filter, matches the selected URL's scheme-and-site prefix, and can cancel before it commits. Deletions survive reopening the store (`recent_check.py`, `history.rs`).
- [x] Delete visits removes only the selected visits and keeps the filter. An unselected visit to the same URL remains visible if it matches, and a nonmatching visit stays in the history file (`recent_check.py`: `check_delete_selection`).
- [x] History selects the next 50 visits from a 205,000-visit timeline. Deleting an imported visit preserves the distinct microsecond timestamps of retained visits (`history.rs`).
- [x] Mouse preferences select current tab, new tab, or delete-visit actions, and set activation and placement for new tabs (`history_panel/visit_rows.rs`: `history_mouse_defaults_and_overrides_choose_the_expected_action`).
- [x] A page process exit does not append a visit or overwrite the recorded title of the stopped page (`test_page_process_exit.py`: `test_stopped_page_reload_button`).
- [x] Refresh changed titles on a fixed cadence while History is visible (default 1,100 ms; `history_panel.rs`: title tick test). The profile history index can persist the new title before the view updates.
- [ ] A zero title interval refreshes immediately.
- [x] Clearing history requires confirmation and empties the panel and file (`history_check.py`: `first Clear history click requests confirmation without erasing`, `second Clear history click empties panel and file`)
- [x] `import_history` merges eligible HTTP(S) visits from a Firefox Places copy at their original times without losing existing visits or adding duplicates; it refuses to replace history in use. The output cannot be the source database or its `-wal`, `-shm`, or `-journal` path, even when the sidecar does not yet exist (`examples/history_import/tests.rs`, `scripts/history_import_check.py`).

### Bookmarks

- [x] The browser stores folders, bookmarks and separators with stable IDs, parent IDs, sibling order and time added. The store starts with Bookmarks Toolbar, Bookmarks Menu and Other Bookmarks, and commits whole snapshots atomically to `$XDG_DATA_HOME/browser/bookmarks.json` (default `~/.local/share/browser/bookmarks.json`).
- [x] An opt-in example imports a supplied copy of Firefox `places.sqlite`, retaining its hierarchy, order, titles, URLs and times. It never discovers a Firefox profile and refuses to overwrite an existing browser bookmark file. The example requires `sqlite3`.
- [x] The Bookmarks launcher opens the linked bookmark tree. Clicking the active launcher again follows `sidebar.active_bookmarks_click`; by default, it keeps the tree unchanged. Folder clicks fold or unfold the tree (`sidebar_footer_check.py`, `bookmarks_check.py`).
- [x] Each bookmark view keeps its folder fold state across restarts (`bookmarks/folding.rs`, `bookmarks_check.py`).
- [x] A bookmark row shows a favicon recovered from the WebKit database when available (`bookmarks_check.py`: `sidebar paints a favicon recovered from the WebKit database`).
- [ ] A bookmark row without a favicon shows a globe (seen in seat screenshots; not asserted by the script).
- [x] A bookmark click reuses the active tab by default. A middle-click opens a background tab by default (`bookmarks_check.py`: `left-click reuses the active tab`, `middle-click loads a new background tab`).
- [ ] New-tab activation and placement, reuse of an already open bookmark tab, and automatic removal are configurable.
- [x] Open in can send a bookmark to an existing tabs panel (`bookmarks_check.py`: `Open in Reddit loads the chosen URL`).
- [ ] Open in accepts a selected set or folder and can target a new tab panel, a new window, or a named container. Opening into an existing or new tab panel does not activate the new tabs.
- [ ] The tree can fold all folders or close unrelated folders while opening a branch. Folder counts and sticky open folders are on by default; highlighting open bookmarks is off.
- [x] The context menu creates folders, edits bookmark titles and URLs, and deletes items.
- [x] The context menu creates bookmarks and separators.
- [ ] Create Bookmark and Create Folder offer a location picker. An expanded folder receives the new entry; a folded folder places it next to the folder. A new folder follows existing folders when created inside an expanded folder.
- [x] The Sort menu sorts selected siblings and expanded descendants by title, URL, or time, in either direction. Name and time keep folders first. URL sort uses the part after the scheme and does not select folder rows (`bookmarks/sorting.rs`, `bookmarks_check.py`).
- [ ] Ctrl-click toggles bookmark selection and Shift-click extends it through visible rows. The context menu can copy URLs or titles in tree order, move selected branches to a folder, and delete the selection as one operation. The warning and undo controls use the Sidebery defaults. Named template copy and URL paste entries are off by default.
- [x] Undo restores deleted bookmark IDs, branch structure and sibling positions without discarding later bookmark changes (`bookmarks/operations.rs`: reversible batch test; `bookmarks_check.py`: `Undo restores the same bookmark and folder position`).
- [x] A drag moves an item into a folder. The store supports sibling reordering and rejects moving a folder into its own branch.
- [x] Hold Ctrl when releasing a local bookmark drag to copy the selection instead of moving it. The copies retain subtree order and have new persistent IDs (`bookmark_copy_count_check.py`; `bookmarks/operations.rs`: copy test).
- [ ] A bookmark selection can open as background tabs by drag to a tab panel. Hover the tab-panel button to expose its tab-tree drop targets.
- [x] Ctrl+D and the outline star use the folder picker by default. Its default location is Other Bookmarks. The filled address-field star opens the editor (`bookmarks_check.py`: `save asks for a bookmark folder`, `filled toolbar star opens the editor`).
- [x] The bookmark format saves a parent page, folder-only groups, and ordered child pages, and decodes them to the same tab tree. If a newly saved folder-only group and its first child page have the same title, restoring the group must keep the child as a separate page (`bookmarks/operations.rs`: `snapshot_distinguishes_a_parent_page_from_a_same_title_child`). Turning off tree saving produces a flat list of pages (`bookmarks/operations.rs`: `round_trip_preserves_parent_pages_nested_groups_order_and_duplicate_urls`).
- [x] Saving a tab panel creates its linked folder and preserves parent pages and child order (`bookmarks_check.py`: `panel save persists a linked folder with parent and child pages in order`).
- [ ] Saving that panel again refreshes its linked folder. The folder picker accepts a folder name, and Alt-click opens the picker even when the panel already has a link. When entries are no longer present, the default asks whether to keep them. Restoration uses the linked folder unless none is set, in which case it asks for one.
- [x] Restore reuses matching tabs in the panel and restores saved pin, fold, custom title, color, and container data (`bookmarks/operations.rs`, `bookmarks_check.py`).
- [x] A linked panel can convert between Bookmarks and Tabs with the same root folder and live tab hierarchy (`bookmarks_check.py`: `tab panel converts to a rooted bookmark instance`, `conversion back to tabs restores the live parent edge and saved link`).
- [ ] Conversion preserves the stable panel ID, navigation position, tab-panel settings, and Bookmark panel view and auto-convert settings. Converting the last tab panel creates a replacement Tabs panel. A tab-panel middle-click can convert or convert and hide; its default remains Unload. A bookmark-panel middle-click can convert; its default does nothing.
- [ ] A bookmark folder opens a prefilled editor for a new Bookmark panel or Tab panel. Alt-clicking New panel opens the folder directly. When enabled on a rooted Bookmark panel, auto-convert opens the clicked page in the converted Tabs panel.
- [x] The launcher uses the active tab panel's linked folder, and a rooted Bookmark panel can switch between a tree and date-ordered recent view without including other roots (`bookmarks_check.py`: `the bookmark subpanel opens the active tab panel's linked folder`, `recent view groups child pages by month and keeps the linked root`). Dates outside the supported calendar range use an Unknown date group distinct from valid months (`scope.rs`: `january_of_year_zero_is_not_grouped_with_unknown_dates`).
- [ ] Bookmark panel menus expose collapse, configuration, hide, remove, and an opt-in paste action. Dropping a tab branch onto a bookmark folder copies it without moving the source tabs.
- [x] The shared menu layout editor edits both bookmark context menus. Named template copy, paste, and Settings in sidebar are off by default and can be added in the editor (`bookmark_layout_check.py`).
- [x] Bookmark Open in lists the window choices, then named tab-panel choices and New panel, then named container choices. Separate the groups with dividers and do not require another submenu to pick a destination. New tab is off by default and remains in the editor. New defaults do not replace stored custom layouts (`menu_parity_check.py` and `bookmark_layout_check.py`).
- [x] Bookmark and bookmarks-panel context menus respect `menu.show_disabled` and `menu.show_icons`. Inactive rows cannot be selected or run (`menu_parity_check.py`: inactive actions and icon space).
- [x] In the bookmarks-panel menu, **Panel settings** opens a separate window for that panel without changing the active tab. The optional **Settings in sidebar** item opens the inline editor. Alt-click exchanges the two destinations (`menu_parity_check.py`: bookmark panel settings, window save and cancel, and inline open).
- [x] Paste accepts plain URLs, Markdown, and HTML links and restores their indented folder hierarchy (`bookmark_menu/clipboard.rs`).

### Preferences and tracking prevention

- [x] Preferences have registered typed defaults, validate choice and integer ranges, persist only changed values in TOML across restart and remove changes on reset. Unknown or incorrectly typed stored keys are ignored (`prefs.rs`: `defaults_are_available_without_a_file`, `set_persists_only_modified_values_and_reload_restores_them`, `reset_removes_preference_from_file`, `rejects_invalid_choice_and_integer_range`, `ignores_unknown_keys_and_wrongly_typed_values`)
- [x] The registry supports case-insensitive preference-name filtering, modified-value reporting and Boolean toggles. Saving the default navigation tokens clears their override immediately, without discarding panel layout changes (`prefs.rs`: `rows_filter_case_insensitively_and_report_modified_values`, `toggle_changes_boolean_preference`, `saving_default_nav_order_removes_the_override_immediately`)
- [x] Settings opens a browser-rendered `about:config` tab; name search filters rows, Boolean and choice changes persist to `$XDG_CONFIG_HOME/browser/prefs.toml` (default `~/.config/browser/prefs.toml`), and reset removes an override (`config_check.py`: `settings-opens-new-config-tab`, `search-filters-rows`, `toggle-writes-only-changed-bool`, `restart-displays-saved-bool`, `choice-saves-google`, `reset-removes-override`)
- [x] An out-of-range integer edit shows an inline error without writing the file (`config_check.py`: `out-of-range-int-shows-inline-error`, `out-of-range-int-does-not-write`)
- [x] `about:config` lists its pages beside their content: Preferences (first, with the search focused), Appearance, Shortcuts, Sidebar styles, Config backup, Local storage and Certificates. Escape goes back to Preferences. Appearance changes the highlight and the interface size (`settings_check.py`).
- [ ] Entering `about:config` in the address field opens the editor; the editor supports modified-only filtering and valid integer edits
- [ ] The browser's internal controls use the dark component theme
- [x] Export and restore selected categories as native local JSON. Start with all categories unchecked. Containers, menu preferences and browser-session favicon images are separate categories. Restoring an older container backup does not release retired container IDs for reuse. Restore only selected categories and reject malformed typed values without changing preferences. Restoring favicons replaces a corrupt cached copy with the validated backup image (`config_check.py`: backup checks; `config_backup.rs`: round-trip, rollback, and corrupt favicon tests).
- [ ] Back up Settings, Sidebar layout, Styles, and Shortcuts, without saved sessions, browsing history, or site data.
- [x] Inspect local profile storage. Confirm before deleting browser-session favicon files and requesting WebKit favicon clearing (`config_check.py`: storage and favicon checks; `config_storage.rs`: clearing tests). Do not remove history, session state, bookmarks, cookies, or other site data.
- [ ] Edit and preview native sidebar and group-page color variables separately. Apply valid CSS color declarations to the selected surface, or reset that surface to its default colors. Arbitrary CSS selectors do not apply to native chrome.
- [x] Preferences control history recording and the default search engine (`history_check.py`: `history remains empty in disabled profile`; `config_check.py`: `plain-query-suggests-google`, `plain-query-navigates-to-google`)
- [ ] Preferences control the suggestion limit, empty-panel hiding, wheel switching, new-tab and page-opened-tab placement, and folded-branch closing
- [x] WebKit Intelligent Tracking Prevention is enabled by default for all sessions. Changing `privacy.tracking_prevention` applies to all sessions and persists across restart (`config_check.py` and `containers_check.py`)

## How it works

- [Engine and page presentation](../wiki/systems/engine.md)
- [Bookmarks](../wiki/systems/bookmarks.md)
- [Recently closed and history](../wiki/systems/recently-closed.md)

## Implementation inventory

- `src/shared_tab.rs` and `src/shared_cli_peer.rs` — socket commands, caller checks and capability discovery.
- `src/engine/failed_requests.rs` — per-navigation resource failure records.
- `src/engine/redirects.rs` — log lines for the redirects of Agent tabs.
- `src/engine/print.rs` — the print portal and the PDF of a page. The [engine patch](../wiki/systems/engine.md#printing) draws it.
- `src/engine/downloads.rs`, `src/browser/downloads.rs` — downloads, and their notices for ordinary tabs.
- `src/engine.rs`, `src/engine/shared_view.rs` and `assets/runtime_capture.js` — capture installation, runtime reads and bounded document records.
- `src/shared_tab/capability.rs` and `src/shared_tab/pin.rs` — per-request Pi capability verification and the pinned server key.
- `src/shared_tab/upload.rs` — reading caller-named files for `attach`.
- `src/engine/cli_page.rs`, `src/engine/shared_view/upload.rs` and `assets/upload.js` — document readiness and input checks for attachment.

- `src/browser/commands.rs` — sidebar commands, active-tab history, and command dispatch.
- `src/browser/mouse.rs` and `src/browser/mouse/wheel.rs` — click, hold, sweep, and wheel actions.
- `src/prefs/mouse.rs` — mouse defaults and choices.
- `src/browser/shortcut_table.rs`, `src/prefs/shortcuts.rs` — every shortcut with its default keys, the refused keys, and how changed keys are saved.
- `src/browser/config_page.rs`, `src/browser/config_appearance.rs` — the settings panel and its Appearance page.

- `src/main.rs` — reads desktop text scale and opens the profile
- `src/browser_app.rs` — shares the profile and engine across windows; coordinates lifecycle, events and session persistence
- `src/browser/windows.rs` and `src/browser/window_picker.rs` — independent window state, tab moves and the destination picker
- `src/browser/private_windows.rs` — private chrome and reopen actions that keep the tabs but not their storage or back/forward history
- `src/engine/windows.rs` — window-scoped views, viewport sizing and previews
- `src/engine.rs`, `src/engine/tab_unload.rs` — WebKit thread: views, input dispatch, tab lifecycle and unloaded session state
- `src/session.rs`, `src/session/database.rs`, `src/browser_app/session_store.rs`, `src/browser/previous_session.rs` — SQLite session database, legacy JSON import, favicon cache, debounced saves, and startup restoration
- `src/engine/osso.rs`, `src/engine/osso/`, `src/browser/tab_engine.rs` — tabs of the experimental Osso engine: process, input, pictures, and the menu action
- `src/engine/session_history.rs` — WebKit back/forward state capture and decoding
- `src/tabs/session_nodes.rs` — ordered tree restoration
- `src/browser/sidebar/tab_rows.rs` — virtual tab rows, including tab search results
- `src/engine/sessions.rs` — normal sessions and site filters, plus an ephemeral session per private window
- `src/engine/tab_containers.rs` — same-tab view replacement for site routing and manual container changes
- `src/containers.rs` — container file, validation and most-specific host rules
- `src/wpe_display.rs` — `WPEDisplay` / `WPEView` subclasses that route `render_buffer` to the presenter
- `src/presenter.rs` — DMA-BUF import, attach/commit, frame callbacks and buffer release
- `src/page.rs` — native surface per tab, bounds, visibility, input, focus, cursor and rounded-corner composition overlay
- `src/input.rs` — GPUI input to WPE keysyms, buttons, modifiers and scroll deltas
- `src/browser.rs` — window shell, tab lifecycle, navigation and UI coordination
- `src/browser/sidebar.rs`, `src/browser/style.rs` — tab rendering, drag and drop, style constants
- `src/browser/sidebar_search.rs`, `src/browser/sidebar_search/keys.rs` — shared sidebar query, temporary panel selection and keyboard results
- `src/panel_layout.rs`, `src/prefs.rs` — stable panel IDs, saved definitions and navigation options
- `src/browser/panel_manager.rs`, `src/browser/panel_manager/editor.rs` — panel editor, removal prompt, and panel behavior
- `src/browser/panel_nav.rs`, `src/browser/panel_nav/popups.rs` — nav layout, picker, search and recently closed launchers
- `src/browser/appearance.rs`, `src/browser/tab_preview.rs`, `src/browser/tab_adornments.rs` — sidebar styles, hover previews and tab markers
- `src/browser/tab_media.rs`, `src/engine/tab_media.rs`, `src/browser/sidebar_notices.rs` — row audio controls and transient or cancellable sidebar feedback
- `src/browser/copy_tabs.rs`, `src/browser/sidebar_notices.rs` — tab copy formatting and actionable notices
- `src/tabs.rs`, `src/tabs/menu.rs`, `src/tabs/restore.rs` — tab tree, selection, saved tab positions, sorting and drop-target rules
- `src/browser/tab_menu.rs`, `src/browser/tab_menu/` — menu overlay, tab commands and panel commands
- `src/browser/tab_lifecycle.rs`, `src/browser/tab_shortcuts.rs` — discarded tab transitions and keyboard navigation
- `src/browser/tab_idle_sleep.rs` — ordinary background-tab sleep deadlines and eligibility
- `src/tabs/closing.rs` and `src/tabs/policy.rs` — close, successor, expansion and depth rules
- `src/browser/tab_close.rs` and `src/browser/sticky_tabs.rs` — close confirmations, replacement groups, tab reveal and sticky rows
- `src/browser/tab_drag.rs` — drag hover actions and timing
- `src/prefs/tab_prefs.rs` and `src/settings/tab_settings.rs` — tab preference declarations and policy values
- `src/browser/controls.rs` — text-field wells and the sidebar palette for `gpui-widgets`
- `src/browser/toolbar.rs` — address field, navigation controls and suggestion dropdown
- `src/browser/panel_commands.rs` — omnibox panel suggestions and actions
- `assets/icons/toolbar-*.svg` — browser-drawn outline icons; see `assets/icons/LICENSE-sidebery` for attribution of the other icons
- `src/settings.rs` — search engines and address resolution
- `src/closed_tabs.rs`, `src/browser/closed_panel.rs` — close stack, Recently closed UI and restore path
- `src/browser/sidebar_transfer.rs` — drops of closed rows and history visits into the tab sidebar
- `src/history.rs`, `src/history/`, `src/browser/history_panel.rs`, `src/browser/history_panel/` — history store and timeline, sidebar view and context menu
- `src/browser/history_actions.rs` — history navigation, title refresh and favicon integration
- `src/bookmarks.rs` — bookmark tree and atomic JSON store
- `src/browser/bookmarks_panel.rs`, `src/browser/bookmark_menu.rs` — bookmark panel, tab-menu save hook, context menus and editors
- `examples/import_bookmarks.rs` — copy-only Firefox Places importer
- `src/prefs.rs`, `src/browser/appearance_prefs.rs`, `src/browser/config_page.rs` — preference store, appearance definitions and internal editor
- `src/browser/config_backup.rs`, `src/browser/config_storage.rs`, `src/browser/config_utilities.rs`, `src/browser/style_variables.rs` — local Settings tools and native color declarations
- `src/stats.rs` — presented frame rate and per-commit cost logging
- `examples/wpe_headless.rs` — headless load-and-dump proof
- `examples/features.rs` — lists WebKit runtime features and their state

## Tests asserting this spec

- `scripts/media_permission_check.py` — microphone and camera with WebKit's mock devices: question, allow, block, navigation, background tab, private window, screen sharing and a call between two peers in one page. Not covered: real devices, and a call through a STUN or TURN server.
- `scripts/print_check.py` — printing against a fake print portal: pages, text, paper, margins, private window, `window.print()`, cancel and failure. `src/engine/print.rs` has unit tests for paper and margins. Not covered: a job on a real printer, and the page when the portal stops.
- `src/shared_tab.rs` and `src/shared_tab/capability/tests.rs` — unpinned refusal, missing, mismatched, replayed and foreign-key capabilities, and exact operation hashing.
- Agent dialog checks (pending acceptance): [`src/shared_tab.rs`](../../src/shared_tab.rs) tests argument parsing, capability discovery and forwarding of the signed session. [`src/engine/script_dialog/tests.rs`](../../src/engine/script_dialog/tests.rs) has an ignored WPE fixture for native and Agent dialog replies; it does not exercise socket targeting or session ownership. [`scripts/agent_dialog_check.py`](../../scripts/agent_dialog_check.py) is the installed-CLI smoke driver for both builds. It checks inspection, replies and stale IDs, not rejection of a different session or Browser instance.
- `scripts/tab_owner_check.py` — two signed sessions in one browser: listing, refused commands, a page-opened tab with a dialog, and owners after a restart, for both builds, and a page-opened tab that a setting moves out of the Agent panel in the full build. `src/session/database_tests.rs` checks a database without the owner column.
- `src/shared_tab/upload.rs` — path, count, size, symlink, directory and FIFO handling.
- `assets/upload.test.js` — target eligibility, origin, form and file-count checks and file input events.
- `src/engine/failed_requests.rs` and `src/engine/shared_view/fixture.rs` — URL sanitization and a local WPE fixture for HTTP 404, runtime reads, navigation reset and dummy-file attach in both builds. The fixture also checks selection by value, the checkbox state after repeated `check` and after `uncheck`, a successful `hover` response and nonzero viewport scroll. It does not assert pointer movement or the absence of a second click. The fixture is ignored by default and does not exercise the shared-tab socket or capability checks.
- `assets/runtime_capture.test.js` — page-script checks for console formatting and forwarding, error and rejection events, location fields, bounds and subframe exclusion.

Local audit evidence for `996f085..28fe703`: `target/runtime-node.log` records 16 passes. `target/runtime-desktop-wpe.log` and `target/runtime-headless-wpe.log` each record one pass of `shared_document_fixture`. `target/runtime-desktop-unit.log` records 42 passes and one ignored private-portal test; `target/runtime-headless-unit.log` records 38 passes. Both unit logs show that an unregistered client cannot discover or call the upload commands. They do not verify production upload refusal for a registered caller or runtime command discovery and dispatch through the socket.

- [`scripts/agent_check.py`](../../scripts/agent_check.py) — exercises the installed CLI against the agent build in a private Cage session, separate from the deployed-unit smoke check.
- [`scripts/identity_check.py`](../../scripts/identity_check.py) — checks full, automation and agent window IDs, profile separation for ordinary launches, and desktop icons.
- `scripts/host_root_check.py` — review, cancellation, root selection, renewal across restart, scope, private rejection and removal. `src/engine/host_root.rs` checks intermediate rotation, dates, names, signatures and TLS purpose. See [Host CA roots](../wiki/systems/engine.md#host-ca-roots) for the WebKit session limits.
- `scripts/site_connection_check.py --trust-rotation-only` — isolated WPE seat; user click retries one rejected leaf, the same leaf stays rejected for another hostname, and a replacement leaf stays rejected for the approved hostname.
- `src/engine/site_connection.rs` — unit tests for SHA-256 DER fingerprint formatting, exact failed-URI/fingerprint matching, and unbracketed IPv6 hosts.
- `scripts/presenter_lifetime_check.py` — private seat; the registry count does not grow after startup during resize and tab churn, and DMA-BUF and FD counts stay bounded.
- `scripts/presenter_failure_check.py` — private seat; a broken Wayland connection exits nonzero with one resource diagnostic.
- `scripts/row_motion_check.py` — private seat; films the sidebar while tabs open and close, with animations on and off.
- `scripts/settings_check.py` — private seat; settings pages, recorded, refused and conflicting shortcuts, and the live interface size.
- `scripts/mouse_check.py` — private seat; default panel shortcuts, empty-panel clicks, rebinding across restarts, wheel preselection, right hold, and middle-button sweep.
- `scripts/keys_check.py` — private seat; auxiliary close guards, hidden picker navigation, numbered panel-local pins, new-tab button placement, History bottom, and keyboard menus.
- `src/browser/{commands,mouse}.rs`, `src/browser/commands/links.rs`, `src/tabs/commands.rs`, `src/tabs/commands/move_items.rs`, `src/prefs.rs` — activation history, mouse placement, branch moves, shortcut validation, and persistence.
- `scripts/command_targets_check.py` and `scripts/command_edge_check.py` — private seats for command targeting, exact moves, folding, grouping, title edits, color inheritance, and Bookmark and History mouse placement.

- `src/input.rs`, `src/tabs.rs`, `src/settings.rs`, `src/history.rs`, `src/prefs.rs` — unit tests cited above
- `src/browser/toolbar.rs`, `src/browser/history_panel.rs`, `src/browser/config_page.rs` — component unit tests; do not prove integrated UI behavior
- `src/engine.rs` — favicon PNG conversion unit test
- `src/bookmarks.rs` — root, edit, persistence, drag destination and sorting unit tests
- `examples/import_bookmarks.rs` — import from a synthetic Places database
- `scripts/bookmarks_check.py` — private seat; bookmark shortcut, star, panel, navigation, folder drag, edit, delete and restart
- `scripts/bookmark_copy_count_check.py` — private seat; named Bookmark search badge, Ctrl-drop of a link and folder, and restart
- `src/page.rs` — corner input mask geometry unit test (passed 2026-11-30; `/tmp/enpass-browser-tests.log`)
- `scripts/smoke.py` — private seat (cage + nested niri); integrated shell, page input, basic navigation, settings and ephemeral session sharing across panels
- `scripts/links_check.py` — private seat; engine link routing, open/close events and favicon event
- `scripts/windows_check.py` — private seat; window creation and closure, window picker, live tab moves and per-window restore
- `scripts/private_windows_check.py` — private seat; cookie isolation, private chrome, history, closed tabs, session restore, and opposite-window menu actions
- `scripts/window_drag_check.py` — private seat; outside tear-off, bookmark hover, and the stationary-release probe for Wayland pointer routing
- `src/session.rs`, `src/session/database_tests.rs` — favicon cache, atomic file replacement, session database round trip, incremental writes, import, and unreadable-database quarantine
- `scripts/session_check.py` — private seat; process restart, lazy navigation, Back, and 4,000-tab startup and scrolling
- `scripts/tab_menu_check.py` — private seat; tab and panel actions, selection, clipboard, keyboard shortcuts, and unloaded view restoration with a per-request document fixture
- `scripts/appearance_check.py` — private seat; hover previews, title wrapping and close controls, audio pause/play, unread marks, badges, copy formatting, and the notification stack
- `src/browser/appearance.rs`, `src/browser/tab_preview.rs`, `src/browser/tab_adornments.rs`, `src/browser/copy_tabs.rs` — appearance and tab-state unit tests
- `scripts/panels_check.py` — private seat for panel creation, editor, order, restart, move, removal, keep-nonempty, and optional nav controls.
- `scripts/tree_check.py` — private seat; opening defaults, fold and close rules, groups, drag hover, panel drops, and sticky ancestor selection
- `scripts/sidebar_check.py` — 11 private-seat cases for tab creation, tree moves, folds, close, pinning, panel navigation, and navigation from an empty panel. Uses favicon and panel-icon colors for geometry and OCR for titles and counts.
- `scripts/layout.py` — shared seat coordinates and OCR regions derived from style tokens, local control offsets and `BROWSER_SEAT_TEXT_SCALE` (default 1.0)
- One-off popup probe (`/tmp/popup-dismiss-probe-dqp8skks/results.json`, 2026-11-30, untracked) — hidden-panel selection, popup dismissal on sidebar/page mouse-down, toggle mouse-down and Escape
- `scripts/history_check.py` — private seat; visit titles, local time, filtering, navigation, suggestions, persistence, clear and disabled history
- `scripts/history_search_scale_check.py` — private seat; 205,000 imported visits, broad query, count and last-result navigation
- `scripts/search_check.py` — private seat; shared sidebar search and panel actions
- `src/browser/sidebar_search/tests.rs` — unit tests for query parsing, preferences, tree filtering and result order
- `src/browser/panel_commands.rs` — unit tests for omnibox command matching and preferences
- `scripts/recent_check.py` — private seat; closed-tab and branch restores, history grouping, selection, filtering, pagination, drag and context actions
- `scripts/sidebar_icon_type_check.py` — private seat; cached shortcut icon pixels, window isolation, unchanged container shortcuts, and Recently closed timestamp sizes.
- `scripts/config_check.py` — private seat; editor, preference validation and persistence, ITP, internal-page visibility and focus
- `scripts/site_data_check.py` — private seat; site data after a stop, a crash and a private window, with and without a container
- `scripts/containers_check.py` — private seat; cookie and localStorage isolation and restart persistence, top-frame routing, tab identity, color marks, ITP and panel defaults
- `scripts/toolbar_check.py` — private seat; navigation, reload, history selection, Escape and address resolution
- `scripts/audio_check.py` — private seat; playback state, badge and mute/unmute
- `examples/cookie_sessions.rs` — two ephemeral sessions do not share cookies (headless WebKit)
- `scripts/scale_check.py` — renders a local fixture on nested niri at scale 13/12. It checks that the requested browser executable is running in the private seat before closing the window and is absent afterward. Pass the binary by path or by name on `PATH`, not a launcher that starts a different executable.
- `scripts/chrome_scale_check.py` — physical chrome dimensions and page zoom at text factors 1.0 and 1.35 on a private fractional-scale output
- `scripts/sidebar_header_check.py` — background edges, glyph centers, wrapped row pitch and navigation modes at both text factors
- `scripts/cursor_css_check.py --osso` checks the Osso tab's named CSS cursors and restoration after a tab switch. `scripts/hidden_tab_timer_check.py --osso` checks visibility events, timer limits and paused animation frames in that engine.
- `scripts/cursor_check.py` — captures cursor screenshots only after the fixture link is visible. Check the cursor shapes by eye.
- `scripts/osso_engine_check.py` — a tab in the Osso engine: menus, separate storage, click, history, tab switch, return to WebKit and a crash. `osso-engine` must be beside the Browser binary
- `scripts/osso_windows_check.py` — windows, dialogs, clipboard and closing of pages in the Osso engine
- `scripts/gpu_check.py` — WebGL, WebGPU presence and VA video decode (9 checks)
- `scripts/webgpu_render_check.py` — a WebGPU frame and a trusted click; `--scene` checks the features of ordinary three.js scenes
- `scripts/webgpu_page_check.py` — CPU and memory of a WebGPU page, its reaction to a drag and its console errors
- `scripts/perf.py` — CPU and frame rate. A new measurement clears the previous `perf.json` in the same output directory so a failed run cannot leave a stale result.

## Known gaps (current cycle)

- [ ] Exercise runtime command discovery and tab targeting through the installed CLI on desktop and headless hosts. Verify capture stays off in ordinary desktop and private tabs.
- [ ] Exercise network and TLS failures. Verify the native Share flow end to end after the Pi session validation decision and implementation.
- [ ] All CLI tabs share one cookie store, so each session uses the sign-ins of the others. The agent build keeps the store in memory until Browser restarts (`src/engine/sessions.rs`); the full build keeps it in the `agent` container.

- [ ] The [W2b panel coverage matrix](../wiki/systems/panel-coverage.md) lists panel and navigation differences from Sidebery.
- [ ] The [W2e coverage matrix](../wiki/systems/sidebar-input-coverage.md) lists native differences and unverified settings and commands.
- [ ] Bookmark result multi-select and History result menus are not available in sidebar search.
- [ ] Importing links dragged from outside the browser into the Bookmark panel is not supported.
- [ ] Mouse parity rows 252, 260, and 261 cannot query Firefox's first-party-domain key. Rows 277, 281, 284, and 287 keep top-level tab branches contiguous. See [Sidebery parity](../sidebery-parity.md).
- [ ] The sidebar has no custom CSS or style-variable editor.
- [ ] The [tab-operation coverage matrix](../wiki/systems/tab-operation-coverage.md) records outstanding Sidebery menu and tab-operation differences.

- [ ] Add a tracked regression test for hidden-panels popup dismissal; the one-off seat probe passed
- [ ] Add automated visual coverage for the complete Firefox sidebar and rounded page frame, including native-page input at the corner
- [ ] Actual audio output in the private seat: only WebKit audio/mute events and sidebar badges are verified
- [ ] A rejected-certificate HTTPS load sometimes ends as WebKit's "Operation was cancelled" page instead of the browser TLS error page. Site information then shows "Connection information is unavailable" and no trust action; reloading shows the TLS error page. Observed in 1 of 6 `site_connection_check.py --trust-rotation-only` runs on 2026-12-08; WebKit did not emit `load-failed-with-tls-errors` for that load. Cause unconfirmed (suspected race with WebKit's navigation preconnect, which the GLib API cannot disable). The browser does not retry; the check fails when it occurs.
- [ ] An Osso engine tab has no own favicon, stop, ad blocking, saved logins or Enpass. Page commands of `browser-cli` refuse it. Its hidden pages keep running. After a restart of Browser the tab opens in WebKit.

## Out of scope

- Download management: no list, pause, resume or cancel for ordinary tabs. Quitting during a download leaves an incomplete `.wkdownload` file.
- Displaying PDFs in the browser: they are saved instead.
- Print preview.
- Cross-profile transfer is out of scope. Native text and URL drops are unavailable; see the [tab-operation coverage matrix](../wiki/systems/tab-operation-coverage.md#native-transfer-limits-and-exclusions).
- Automatic Firefox bookmark profile discovery or import: the example accepts an explicit copy of the database only
- X11 sessions: pages are presented on Wayland subsurfaces
- Saved snapshots (Sidebery `snap*` settings, viewer, export and Sidebery snapshot import): removed on 2026-12-11. The crash-safe session database is the only saved tab state. Old files in `$XDG_DATA_HOME/browser/snapshots/` are left on disk and ignored.
