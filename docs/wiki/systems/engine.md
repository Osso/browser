# Engine and page presentation

How WebKit pages get from WPE WebKit onto the GPUI window. Contract:
[docs/specs/browser.md](../../specs/browser.md).

## Browser-local TLS module

Both [RM builds](../../specs/browser.md#rm-deployment) include the patched glib-networking GnuTLS module. For a browser that runs from a Cargo target directory, run `python scripts/build_browser_tls.py --target-dir <target>` to place the module at `<target>/browser-tls/libgiognutls.so`. The browser finds `browser-tls/libgiognutls.so` relative to the parent of the directory that contains its executable, then mounts the module read-only at GIO’s normal module path in its own mount namespace. With automation, the browser uses the same module without importing the normal profile’s CA roots or site approvals.

The stock 2.90.1 backend retains resumable TLS state after an application accepts a certificate with validation errors. WebKit’s normal and private sessions can use the same network process. The local change excludes these connections from reusable TLS state, rather than disabling resumption for normally validated peers. On dependency updates, review the upstream source, checksum and patch, then run `scripts/shared_certificates_check.py` against the built browser. Retire the patch when unmodified upstream passes the same normal/private TLS check. Never install this module over the system copy.

### Host CA roots

A host approval pairs one exact hostname or IP address with a root CA in
`certificate-approvals.json`. Normal windows and containers share it. Private
and automation views do not use it. Unlike a leaf approval, it can cover new
site certificates and intermediates that chain to the same root. It changes
neither browser-wide nor system trust.

In Site information, **Trust this certificate** sends the rejected tab, URI
and leaf fingerprint. The engine checks that the tab still has the same
rejected load. When `UNKNOWN_CA` is the only TLS error and the chain has a CA
above the leaf, `host_root::presented_anchor` picks the top one: the root, or
the intermediate when the server omits the root (Caddy's local CA sends only
leaf and intermediate). The rejected leaf must verify under it before the
engine saves the approval and reloads the page. A self-signed leaf, or a load
with other errors, gets a leaf approval instead.

`src/engine/host_root.rs` uses the `openssl` crate because WebKit’s host
exception accepts a leaf, not a CA. OpenSSL verifies a root’s self-signature
and builds a fresh trust store with that CA alone, with `PARTIAL_CHAIN` so an
approved intermediate can end the chain. Peer issuers are untrusted
chain inputs. Verification checks signatures, validity dates, TLS server
purpose and the DNS or IP subject alternative name.

On a later main-document TLS failure with only `UNKNOWN_CA`,
`site_connection.rs` tries each saved root for the exact host separately.
Only a valid chain triggers `allow_tls_certificate_for_host` for that leaf in
the current network session and a retry of the failed URI. Otherwise the
browser shows the TLS error page. This is not general CA trust for subresources.
Removing the root stops future checks against it, but WebKit retains leaves
already allowed in each session until the browser restarts.

## Threads

| Thread | Owns | Talks to |
|---|---|---|
| GPUI (main) | window, shell UI, one native composition surface per tab | engine via `Command`s; receives `Event`s |
| `webkit` | default GLib context, `WebView`s, our `WPEDisplay`, the `Presenter` | Wayland requests on GPUI's `wl_display` |
| `wayland-present` | the presenter's Wayland event queue | forwards `PresentEvent`s to `webkit` |

Channels are `futures` unbounded channels; neither side polls.

After closing the views, the engine schedules GLib loop exit at idle priority.
This lets WebKit dispatch queued page closes before thread teardown. Otherwise
`RunLoop::threadWillExit` can destroy a pending close under the queue lock.
Checking an unresponsive process for cache reuse then tries to dispatch back
onto that same locked queue. `python -B scripts/engine_shutdown_check.py
 target/release/browser` checks SIGTERM and the saved tab on a private seat.

## Desktop process diagnostics

The desktop Browser listens at `$XDG_RUNTIME_DIR/browser/processes.sock`. A connection requests one snapshot. The client and server each check that the peer has the same OS user ID. This socket is separate from the signed shared-tab socket.

The GPUI thread collects tab IDs, kinds and owners from open windows. The WebKit thread reads the current URI and main-frame host PID from each existing WebView. It uses the read-only `web-process-pid` property from the [Halcyon patch](../../../prototypes/wpe-webgpu/README.md). The result is a point-in-time snapshot: a navigation can change a tab's PID. It does not list network, GPU or other WPE processes that do not host a reported main frame.

## Frame path (zero-copy)

1. `Page::add_tab` creates a gpui-fast native surface (`WindowComposition::create_native_surface`): a desynchronized `wl_subsurface` with a `wp_viewport` sized to the page area's logical bounds. Its `wl_surface` pointer goes to the engine in `Command::Open`.
2. `wpe_display.rs` registers `BrowserWPEDisplay` (subclass of `WPEDisplay`) and `BrowserWPEView` (subclass of `WPEView`) with raw GObject calls. The headless types are final, so the display wraps an inner `WPEDisplayHeadless` for `get_egl_display` / `get_drm_device`, and creates `WPEToplevelHeadless` toplevels.
3. WebKit calls the view's `render_buffer` with a `WPEBufferDMABuf`. `presenter.rs` imports each buffer once (`zwp_linux_buffer_params_v1.create`, waiting for `created`; never `create_immed`, whose failure is a protocol error that would kill GPUI's connection too), then attaches, damages, requests a frame callback and commits.
4. The frame callback becomes `wpe_view_buffer_rendered`; `wl_buffer.release` becomes `wpe_view_buffer_released`. `buffers_changed` destroys `wl_buffer`s of buffers WebKit dropped. When `render_buffer` fails (a compositor that rejects the buffer, or a shared-memory buffer on a host without a graphics card), WebKit ends the frame but keeps the buffer, so `presenter::render` releases it. Without that, each frame costs the page process a file descriptor until it ends at 1024.
5. GPUI positions and shows the surface: `set_bounds` (device pixels) follows the page element's layout, and `set_visible` shows only the active web tab when its page is not stopped. A stopped page hides its native surface so the “Page stopped” message and Reload button replace the frozen content; it does not reload automatically. After each show or hide, `Page::show` sends `Command::SurfaceShown { tab, visible }`. A hidden surface may get no frame callback, so while it is hidden the presenter does not commit: it acknowledges each frame at once and keeps the newest as the front buffer, which the next show attaches. See [Background DOM timers](#background-dom-timers) for the effect of view mapping on timer scheduling.

The `wl_surface` belongs to GPUI's connection. The presenter wraps it with `ObjectId::from_ptr` on a `Backend::from_foreign_display` connection (libwayland, `client_system`), so requests share GPUI's socket while events for objects it creates land on its own queue.

Lifetime: `Command::Close` makes the engine forget the surface, then it answers `Event::Closed`; only then does the page remove the surface from the composition. `Engine::drop` joins the WebKit thread after it closes every tab.

### Background DOM timers

`OpenHooks::connect_tab` enables `HiddenPageDOMTimerThrottling` on each WebView. WebKit decides when a page is visually idle and applies the throttle. The engine unmaps ordinary background views and maps them again on selection. It keeps loaded `browser-cli` views mapped even when their surfaces are hidden, so hiding the surface alone does not make WebKit treat those pages as hidden.

This changes DOM timer scheduling, not tab unloading. No CPU or power savings have been verified.

### Rounded page corner (gpui-fast)

The shell places the page inside an inset blue border. A rectangular native
surface cannot be clipped by an ordinary GPUI element. `Page::corner_overlay`
paints the upper-left border arc and frame mask on the gpui-fast composition
overlay, above the native surface and below deferred menus. It also inserts
mouse-blocking hitboxes for the masked part of the inner arc; the visible
part of the page keeps its normal input region. The page's native surface and
DMA-BUF frame path stay unchanged.

### Subsurface position workaround (gpui-fast / niri)

gpui-fast recreates `wl_subsurface` on show. On niri, a parent commit alone does not apply the recreated subsurface's position; an unchanged page can stay at the window origin and cover the sidebar and toolbar. `Command::SurfaceShown` with `visible: true` makes the presenter commit and flush the existing child `wl_surface` without a new buffer. The command must follow the show requests on the shared Wayland connection. Retire it when gpui-fast keeps subsurfaces across hide/show or niri applies the parent-committed position without another child commit.

### Vulkan resize and registry lifetime

GPUI's `WgpuRenderer::update_drawable_size` reconfigures its swapchain on a
Wayland resize. `wgpu-core` validates each configuration by querying Vulkan
surface capabilities. Mesa opens a temporary `wl_registry` for each format
and present-mode query. Without `wl_fixes`, destroying the local proxy does
not release its ID on the compositor. The presenter's DMA-BUF path does not
issue these queries.

The [local wgpu-hal patch](../../../vendor/wgpu-hal/src/vulkan/swapchain/native.rs)
caches successful format and present-mode results per Wayland Vulkan surface
and physical device. Surface support, image-count and extent queries still
run, and a new surface gets a new cache. Remove the patch when the unpatched
stack passes `scripts/presenter_lifetime_check.py` on a compositor without
`wl_fixes`. The check uses Mesa Vulkan and counts all `get_registry` requests
after both tabs and the shell have started.

### Wayland failure

The presenter retains its existing reader error log. If the shared display
is still healthy, the reader sends `Event::Failed` through the engine to the
window. If the shared display has a fatal libwayland error or socket hangup,
the reader logs it and waits up to 5 s for GPUI, which detects the same failure,
saves the session and quits. If GPUI does not quit, the reader ends the process
with status 1. After the save, the quit observer makes the same check while GPUI
still owns the display and also ends with status 1. Both use `_exit`: C exit
handlers unload the NVIDIA driver while other threads still use it, which
crashed the Agent during a unit stop. No path restarts or reconnects.

A failure adds one diagnostic line with errno, the highest sampled
client-side Wayland ID (DMA-BUF global, buffer params and frame callbacks),
open FD count, VmRSS in KiB and uptime in ms. The sampled ID is a lower bound
on the object-map high-water mark, not a live object count. The fatal line
is emitted only once across the two threads. `scripts/presenter_failure_check.py`
cuts just the browser's socket after a WebKit frame and checks the exit status,
diagnostic fields and that a tab opened just before is saved, while the private compositor continues to respond.

The original ENOMEM site is not known. In libwayland 1.26.0, map insertion
extends `wl_array` one slot at a time; its limit and gap checks set `ENOSPC`
and `EINVAL`, respectively. Allocation can fail when the backing array,
message ring or event closure grows. A single incoming message above the
4 KiB protocol limit is rejected with `E2BIG`. The ancillary-FD ring overflow
path reports `EOVERFLOW`, not `ENOMEM`; a `recvmsg` syscall failure can still
reach the display error. A compositor `wl_display.error` with code
`no_memory` also maps to `ENOMEM`.

## Tab lifecycle and link routing

`Engine::allocate_tab_id()` and the engine's page-open hooks use the same
atomic `TabId` counter. `Command::Open` creates a view on the session indexed
by the selected panel (`container` in the engine API).

| Link action (fixture in `links_check.py`) | WebKit signal / decision | Engine result |
|---|---|---|
| Plain left-click | Normal `NavigationAction` policy | No interception; opener navigates |
| `target=_blank` | `create` | Return related view; `Opened { background: false, ... }` |
| `window.open()` | `create` | Return related view; `Opened { background: false, ... }` |
| Middle-click on a plain link | `decide-policy`, `NavigationAction`, `LinkClicked`, button 2 | Ignore opener decision; load URI in related view; `Opened { background: true, ... }` |
| Ctrl+left-click on a plain link | Same decision, WPE `KEYBOARD_CONTROL` modifier (0x1) | Same background-open path |

The `create` path lets WebKit perform the navigation; the policy path loads
the intercepted URI explicitly. Both create views with `related_view(source)`
to use the opener's network session. The engine keeps those views in
`pending` and sends `Event::Opened { tab, opener, background }`. Until the UI
creates a composition surface and sends `Command::Attach { tab, surface }`,
the presenter acknowledges and releases their buffers without importing or
displaying them. The WebKit `close` signal sends `Event::CloseRequested(tab)`;
the UI decides whether to send `Command::Close(tab)`.

`Command::Reopen { tab, container }` replaces a view on the destination panel's
session. It removes the old view from the presenter, registers the new view on
the existing surface, restores mapping if active and loads the previous URI.
`EngineTab::close` disconnects the retired view's stored close-signal handler
before calling `try_close()`. Otherwise WebKit emits the same `close` signal
as `window.close()`, which would request closure of the replacement tab with
the same ID. The same retirement path serves explicit closes and failed
pending-view attachment.

## Osso engine tabs

`Command::OpenOsso` retires the WebKit view like an unload and starts one
`osso-engine embed` process for the tab. The program is beside the Browser
binary; without it the menus do not offer the action. `deploy.sh` ships one
recorded build, checked by SHA-256.

The two sides exchange JSON lines and file descriptors over a socket. The
engine paints on the processor into shared memory, and `osso/screen.rs`
attaches those pictures to the tab's `wl_surface`. Sizes are checked first,
because a wrong one is a protocol error that ends the connection of all
windows. The engine confines its own page and network processes and keeps the
storage in memory. The protocol is in `docs/specs/embedded.md` of osso-engine.

A page can open windows. `osso/process.rs` finds a new number in the state
report of the engine and sends `Event::Opened`, as for a WebKit pop-up; the
answer `Command::Attach` gives the window its surface. The tabs share one
process, which ends with the last of them. The engine paints one window at a
time, so `Output` keeps the number of the window that its surface belongs to,
and drops pictures of another one. The engine starts visible. For a hidden surface, `Output` sends
`{"visible": false}` before opening the URL. It then sends each visibility change. Detach and
retarget hide the output until the next surface is shown.

After an uncancelled DOM secondary press, the engine sends
`{"context_menu": WINDOW_NUMBER}`. `osso/process.rs` maps the reported number
to a tab. If that Osso tab is active, Browser opens its existing overlay at the
pointer. The menu uses Browser's navigation, reload, and engine-switch actions;
no WebKit context-menu invocation is created.

The tab also stays in the list of unloaded tabs, so waking it returns to
WebKit with its old history. If the Osso engine went to another address, WebKit
loads that address after it restores the history.

## Shared browser

An ordinary launch listens on `$XDG_RUNTIME_DIR/browser/shared-tab.sock`. `src/browser_app/cli_targets.rs` enumerates tabs in the window model rather than enumerating only loaded WebViews. A page command resolves its target ID in that model. `src/browser/cli_target.rs` can wake an unloaded tab without activating it. The engine sends the operation to that tab’s WebView; it does not send input to the system compositor. See the [browser spec](../../specs/browser.md#shared-browser) for CLI selection and verification.

### Tab owners

`src/shared_tab.rs` passes the session from the verified Pi capability with
every request. `src/browser/cli_target.rs` stores the owner on the tab, and
`src/browser_app/cli_targets.rs` looks up a tab only among those the session may
use. The session database keeps the owner in the nullable `cli_owner` column.
The schema version did not change, so an earlier release can still open the
database. The listener in
`src/browser_app/cli_targets.rs` checks the instance before tab lookup.

`Command::EnableAgentDialogs` installs the Agent handler before the initial
navigation. `src/engine/script_dialog.rs` retains the pending WPE dialog in
its view instead of sending an `Event::ScriptDialog` to GPUI. The native
desktop dialog path still sends that event. `src/engine/cli_page.rs` handles
dialog commands directly and rejects other commands routed through `CliPage`
while the dialog is pending. Navigation start, web-process termination and
view retirement cancel the pending dialog.

See the [Agent dialog contract](../../specs/browser.md#agent-javascript-dialogs)
for the socket format and access rules.

## Enpass view and message routing

The browser connects directly to the running Enpass app. See the
[Enpass spec](../../specs/enpass.md) for the requirements and app protocols.

### Passkeys

`src/engine.rs` supplies a `UserContentManager` for each newly opened or
reopened `WebView`, including related views opened by the page. It installs
`assets/enpass/inject.js` in the page world and `assets/enpass/bridge.js` in
an isolated world named `enpass`, both at document start and in the top
frame only. The native message handler belongs to the isolated world.

WebKit can reuse the opener's native content controller for a related view,
even when the view has a distinct `UserContentManager` property. The signal's
manager is therefore not a reliable identifier of the requesting tab. The
engine routes messages by the originating committed document instead. A
binding belongs to the specific view, and its origin comes from that view's
committed URI, not the opener or page data. The isolated bridge reads
`self.origin`. The engine rejects a request if that value does not equal the
committed origin, which also rejects opaque origins. The bridge and native
handler enforce input bounds before the socket exchange.

A new commit refreshes the binding, including for restored documents. Navigation
start or view retirement invalidates the binding and cancels pending work.
Each view can have one waiting or active passkey request. Only active requests
hold one of two browser-wide approval slots. Native validation or capacity
rejection returns `not_allowed`; a missing document binding or cancellation
of a pending request returns `cancelled` to that request.

#### Availability and conditional sign-in

`PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable()` checks
whether the document origin matches the committed origin and `src/enpass.rs`
can connect to the local Enpass socket. The probe closes the connection
without sending a request or opening a prompt. It runs independently of pending
requests and does not check vault state, accounts or USB devices.
`isConditionalMediationAvailable()` checks only for a secure top frame.

A conditional `navigator.credentials.get()` waits in the view without a
prompt or approval slot. An explicit `get()` or `create()` for a public key
cancels the waiting request with `AbortError`. When the user clicks the key
icon in an eligible field, `assets/enpass/inline.js` reports whether the last
`autocomplete` token is `webauthn`. Only then does the engine attach the
waiting request ID, if any, to the inline picker. Selecting **Use a passkey**
sends `Command::UsePasskey { tab, query }`. The engine checks the query,
document, origin and request ID, then cancels the login lookup and starts
normal sign-in. Opening the picker alone does not start the provider chooser.

#### Registration and sign-in

`navigator.credentials.create()` requires ES256 (`-7`) among the site's
public-key algorithms. `src/enpass.rs` builds client data from the challenge,
committed origin and operation (`webauthn.create` or `webauthn.get`). The
provider receives the client-data hash and the relying party ID. Registration
includes the user, excluded credential IDs and resident key preference;
sign-in includes the allowed credential IDs.

For sign-in and registration without an attachment constraint,
`src/security_key.rs` starts `browser-security-key` to show the committed
origin and provider choices in `/usr/bin/zenity`. A required attachment skips
this chooser for registration. Only the selected provider receives the request.
Cancellation or failure does not try another provider or WebKit's public-key API.

| Attachment | Registration transport | Provider |
|---|---|---|
| `platform` | `internal` | Enpass handles unlock, Save, pairing and required user verification. Closing the socket cancels a pending prompt. |
| `cross-platform` | `usb` | The helper uses system `libfido2` and native device prompts. |

For sign-in, `src/security_key.rs` passes the committed origin and the password
picker's process-local `picker_code()` to the native chooser. The helper checks
for eight hexadecimal digits and shows **Browser code** beside the origin.
Only an Enpass selection makes `src/enpass.rs` wrap the original `get` object
in `picker_get` with that code. Registration sends `create` unchanged. Neither
USB device requests nor page replies carry the code.

Enpass authenticates the installed browser on each connection. The first
**Pair and sign in** or **Pair and fill** approval records the executable path
and primary vault, not the process code. The two native flows share that record
across locks and restarts. A paired provider choice replaces a second approval
for one matching passkey, not account selection for multiple matches, unlock,
fresh user verification when required, or registration **Save**. Ordinary
`get` and `password` requests still need approval. See the Enpass app's
[native picker contract](../../../../enpass/docs/specs/browser-logins.md#native-browser-picker).

For USB registration, `src/security_key/registration.rs` checks the original
attestation and authenticator data before it zeros the AAGUID and returns
`none` attestation. The page receives the public key, not the private key.
An excluded credential returns `InvalidStateError`.

The USB assertion route passes the validated origin, RP ID, client-data hash,
credential allow-list and user-verification requirement to the helper. The
device backend in `src/security_key/device.rs` requires user presence and
returns raw authenticator data. For required user
verification on a key with a configured PIN and no built-in verification, the
backend returns `PinRequired` before the first assertion; the helper then
requests the PIN and retries with that PIN. With a PIN, the backend does not
set the built-in user-verification option, but a required request still
requires the signed user-verification flag in the returned authenticator
data. The helper displays the device and touch prompts and handles one PIN
request without passing the PIN to the page or the browser process.

Navigation or view retirement cancels pending work. The browser's helper
guard sends `SIGKILL` to the helper's process group when the owning task is
dropped, including its dialogs. A cancelled helper dialog returns denial in
the helper.

#### Local fixtures

`scripts/enpass_check.py` uses separate localhost origins for denied pairing,
paired sign-in and platform registration. The revised [private seat steps](../../specs/enpass.md#revised-private-seat)
are UNVERIFIED.
`scripts/security_key_check.py` uses a synthetic ES256 key for registration
and sign-in. It also checks that cancelling a pending simulated touch produces
no additional verified assertion. Its PIN-only fixture
(`?discoverable`, `BROWSER_SECURITY_KEY_PIN_ONLY=1`, `check_discoverable_pin`)
exercises required verification with an empty allow list: PIN prompt before
touch, then one assertion that the mock records as `discoverable_pin`. The
fixture replaces device I/O. These scenarios do not establish a successful
seat run, real hardware compatibility or acceptance by a live site.

### Identity address fill

`assets/enpass/address.js` runs in the top-frame Enpass world. It requires one
text input each named `address_line1`, `city` and `zipcode` inside the same form.
Optional Country and State controls are unnamed single selects immediately
after buttons with `role="combobox"` and the corresponding labels. A trailing
required-field asterisk is ignored. Duplicate
recognized controls make the form ineligible.

On a trusted click, `inline.js` captures the exact form controls and sends
`open_logins` with an `address_request` ID. The active desktop tab can request
manual fill even in the Agent container. The `automatic` flag only controls
automatic password fill. The native
**Enpass address** popup shows the Browser code and **Waiting for Enpass…**. The engine sends `picker_address` with the committed origin, document
ID and Browser code instead of looking up logins. The request ID stays in the
browser. Paired Enpass can return a single address directly or prompt for
setup or selection. Browser processes the same reply in either case.

The engine forwards only the five address strings to the isolated world. It
checks the origin, document ID and request ID, then consumes the captured target
before filling. The helper matches enabled options by value, then by visible
text, ignoring case and surrounding spaces. It fills Country before State and
allows the page to update the options on the original State select. It sends
`input` and `change` events for changed controls and stops if the original form
or a captured control no longer belongs to the document. The engine uses the
same cancellable operation as the login picker.

### Username and password autofill

| GPUI / engine message | Implementation |
|---|---|
| `Event::LoginEligibility { tab, eligible }` | Reports whether the tab has a supported committed origin. Navigation start clears eligibility; commit sets it from the new origin. |
| `Event::OpenInlineLogins { tab, target, field_bounds }` | Opens the native popup for the requesting field. The target binds the query to its document and carries an address request ID or a conditional passkey ID when applicable. |
| `Command::QueryLogins { tab, query, inline }` | Replaces the previous query for the tab. Routes an [address request](#identity-address-fill) to Enpass. Username-only steps send `logins` for the committed origin. Password and toolbar lookups send `picker_logins` with that origin, document ID and browser code. |
| `Event::Logins { tab, query, result }` | Returns `Accounts`, `Locked`, `CannotConnect`, or `LoadFailed`. The picker ignores results for a different tab or query. |
| `Command::FillLogin` | A native row selection names an account from the current lookup. Username-only selection uses metadata; password selection spends the engine-held ticket through `picker_fill`. The engine checks the document again before filling. |
| `Command::CancelLogins { tab, query }` | Aborts the matching operation. |
| `Event::LoginFillFinished { tab, query, outcome }` | Reports `Filled`, `Denied`, `NoField`, `Unavailable`, or `NoAddress` for a completed fill operation. `NoAddress` maps from the address reply `no_credential`. |

The inline field button is a 24 CSS pixel icon. Its right edge sits 8 CSS
pixels inside the field's right edge (`rightInset = 8` in `inline.js`),
clamped to stay inside the viewport, and it is centred vertically on the
field. On an inline click, `assets/enpass/inline.js` sends the field's CSS bounds.
The engine applies the view zoom, clips the rectangle to the native view and
rejects invalid or invisible bounds. `src/browser/logins.rs` adds the page's
window offset and anchors the list's top right to the field's bottom right in
a deferred GPUI layer above WebKit. The list should flip above the field when
space below is insufficient. The toolbar supplies no field bounds and keeps
the list at the right below the toolbar. Rendered placement is UNVERIFIED.

A paired native row selection authorizes one matching password fill. A vault
lock invalidates outstanding tickets. Only a successful manual password
selection since unlock grants the current browser process delegated access
in Enpass. Lock or browser exit ends that grant. Saved pairing and passkey
sign-in alone do not grant it.

For [delegated fills](../../specs/enpass.md#agent-requested-exact-account-autofill),
Browser checks the pinned Pi signature for each request. It takes `pid` from
`SO_PEERCRED` and `dev` and `ino` from the pidfd returned by `SO_PEERPIDFD`
on the same socket. Browser cannot inspect the CLI executable inside the TLS
namespace. Enpass checks it outside that namespace. Browser sends `verify_cli`
before listing `enpass_fill` in `capabilities` and again before dispatching a
fill, even if the tab or document later fails validation. A `verified` reply
is not a password grant.

For a fill, the signed instance must match the current Browser instance.
The signed tab ID selects the view. Browser derives the origin and document
ID from the committed view and checks them again at delivery. After the
view and fields pass preflight, Browser sends `agent_fill_v2` with the same
caller identity so Enpass can check it again. Browser monitors the socket
and pidfd for a full socket close or process exit until the fill completes.
Neither process retries with the old request.

#### Manual pair capture and identity-only fields

Clicking a field button runs `capturePickerTarget(input)` in `inline.js` and
clears any stored automatic pair. `loginPair(form)` returns a pair only when
the form has exactly two exposed login fields, in order: an identity field
whose type is not `password`, then a `password` field whose `autocomplete`
does not include `new-password`. Exposed means a visible rectangle, not
disabled, and the composited hit at the field centre is the input or its
`<label>` control.

- Click the identity field of such a pair: the fill target becomes the pair's
  password field, the pair is stored in `__enpassPair`, and the picker is not
  username-only. The lookup takes the password path (`picker_logins` plus
  ticket), not the metadata-only path. On selection, `fill.js` requires the
  captured identity, password and form to be unchanged and connected, then
  writes both fields, dispatching `input` and `change` after each field so a
  controlled form cannot restore the other field from the first write.
- Click a password field directly: no pair is captured and the picker is not
  username-only. `fill.js` uses the preceding username field in the form, if
  any, without the captured-pair identity lock.
- Click an identity field with no valid pair, for example a lone
  email or text field: the target stays the clicked field and the picker is
  username-only. The lookup sends metadata-only `logins`, selection fills from
  the username argument, and `fill.js` requires a null password and writes
  only that field.

#### Automatic completion for one paired exact-origin match

Automatic completion is on only in a non-ephemeral `browser` view outside
the agent container; the engine passes `__enpassAutomatic` to the isolated
world at document bind. When on, `inline.js` watches the document. It
requests a fill only for an empty sign-in pair: the document is visible and
focused, there is exactly one exposed password field in the document, that
field's form yields a valid pair as above, both values are empty, and the
form's `action` origin equals `self.origin`. It posts `auto_fill` once,
disconnects the observer, and stores a recheck closure over the same
identity, password and form nodes.

The engine accepts the request only if automatic completion is on for the
view, no automatic task is running, no login operation is pending, and the
bound committed origin equals the reported document origin. It sends
`request_automatic_fill(origin, document)` and, on a password reply,
rechecks the committed origin before evaluating `fill.js` in `automatic`
mode. That script rechecks the stored pair and refuses to write to a field
that is no longer empty, writes username then password, and focuses the
password field only if focus is outside the form. It does not submit.

On the Enpass side, `auto_fill` requires a verified peer connection and a
non-empty document. `automatic_login` returns denied, with no prompt, unless
the vault screen is `Unlocked`, no sign-in is pending, the origin is not in
sign-in cooldown (expired cooldowns are pruned at check time), a primary
vault is open, and the peer is remembered for that primary vault path. A
configured PIN fills in this state; PIN lock is not `Unlocked`, so it blocks.
`read_automatic_login` then requires exactly one active login whose saved
website URL has scheme `http` or `https` and whose serialized origin equals
the committed origin exactly — same scheme, host and effective port, with no
parent-domain or subdomain matching — with a non-empty username and a first
non-empty password field. No match, ambiguity, or a missing field is denied.
Automatic completion grants no delegated CLI access. Disconnecting the
socket denies an in-flight request, as for other password requests.

The password reply stays on the engine side. Before it evaluates
`assets/enpass/fill.js`, the engine checks that the view still exists and its
current origin matches the request. The script runs in the isolated `enpass`
world and checks the top frame, origin, and committed document ID again before
it writes to the form. `LoginList` Debug output contains only the account count
or status. The engine does not log fill-script exceptions because their text
can include the password.

## Tab state and navigation

| Command / event | Implementation |
|---|---|
| `Event::Loading { tab, loading }` | WebKit `is-loading` property |
| `Event::Audio { tab, playing, muted }` | `is-playing-audio` and `is-muted` properties |
| `Command::SetMuted { tab, muted }` | Calls `set_is_muted` |
| `Event::Favicon { tab, uri, png }` | `page-icons` property, cached favicon database, or successfully decoded inline icon; for native icons select the icon nearest 32 px, convert premultiplied native-endian BGRA to straight RGBA PNG; share bytes via `Arc` |
| `Command::Back`, `Forward`, `Reload`, `Stop` | Calls corresponding WebKit methods on the tab |
| `Event::Navigation { tab, can_back, can_forward }` | Reads WebKit history availability on signal hookup, URI changes, load commit and finish |
| `Command::SetTrackingPrevention(bool)` | Calls `set_itp_enabled` on every panel session and logs all read-back values |

On view creation, the engine sends initial loading, audio, favicon and
navigation events before receiving further property changes. The session's
website data manager enables favicons. WebKit may not restore `page-icons`
when navigating back to a cached page. On load finish, the engine queries the
view's session favicon database asynchronously for its URI. It emits a cached
icon only if the view still exists at that URI and has no current page icon.
A same-origin route change keeps the displayed favicon and its cached
reference together. Leaving that origin clears both.
A successfully decoded inline favicon blocks later native `page-icons`
events and database results. The block ends when the inline favicon is
removed or another document commits.
The browser sends `SetTrackingPrevention` from its preference store at startup and on changes;
ITP is not hard-coded in session creation.

## Input

Over a native surface gpui-fast skips bubble-phase mouse listeners and its hit test stops at the surface. So:

- pointer input comes from `WindowComposition::on_input` (window-content logical pixels) through a channel into `Page::pointer`; a press captures the pointer until release, so drags keep reporting outside the page;
- the page sets the window cursor (`set_window_cursor_style`) from the active tab. WPE's `set_cursor_from_name` and Osso's `PageState.pointer_shape` use `wpe_display::named_cursor` and send `Event::Cursor` for that tab;
- keys and focus stay on the page element's `FocusHandle`.

## Scale

[New views](../../../src/engine/view_zoom.rs) use the GNOME desktop text factor
as the default page zoom. When navigation commits, a [saved zoom level](../../../src/engine/site_zoom.rs)
for the exact HTTP or HTTPS hostname replaces that default. For example, a
saved level of 120% stays at 120% even if the desktop factor is 1.35.

[Osso](../../../src/engine/osso.rs) reads the same zoom store at startup and on address changes. Browser sends `RestoreOssoZoom` on the URI event. It divides the logical page size, pointer coordinates and precise scroll distances by the zoom and multiplies the render scale by it. The frame keeps its device-pixel dimensions.

Output scale is separate from page zoom. WebKit truncates the scaled WPE
length. niri rounds both scaled surface edges and subtracts them. On each
axis, [`align_page_axis`](../../../src/page.rs) tries the logical length and
then one pixel more to match that span. If WebKit skips the target size,
the browser moves the far edge out by one logical pixel only if the larger
buffer fits exactly. Otherwise it keeps the original sizes.

At 13/12 scale, a surface 896 logical px wide at x = 276 spans 971 device px
(1270 − 299). Previously, niri stretched a 970 px buffer to 971 px. Now
`Command::Resize` sends WPE a width of 897 logical px, which produces a
971 px buffer without moving the surface edges.

## Page text in the private Halcyon engine

At startup, [the WPE display](../../../src/wpe_display.rs) maps GNOME's
antialiasing, hinting and subpixel order to WPE settings. With `rgba` and a
known subpixel order, opaque tiles keep LCD antialiasing. A transparent layer
can be composited over a different background, so LCD text on it can look too
heavy.

The [private Halcyon build](../../../prototypes/wpe-webgpu/README.md) applies
[transparent-text.patch](../../../prototypes/wpe-webgpu/transparent-text.patch)
to WebKit, not to the system library. It changes Skia's pixel geometry to
`kUnknown_SkPixelGeometry` only for non-opaque `BitmapTexture` surfaces and
alpha-capable `CoordinatedTileBuffer` tiles (CPU and GPU paths). This selects
grayscale instead of LCD for those tiles without changing the display settings.

[The page text check](../../../scripts/page_text_check.py) compares identical
text on an opaque background and a transparent `translateZ(0)` layer. At 13/12
output scale and 1.0 text scale, the rows are 52 physical pixels apart, so they
align on the same pixel grid. The check requires more than 500 dark pixels per
row, more than 100 LCD fringe pixels on the opaque row, and transparent-row ink
(sum of `255 − green` per pixel) within ±10% of the opaque row. It records both
rows in `results.json` but does not require zero fringes on the transparent row.

## Printing

Upstream WPE cannot print: WebKit compiles its PDF drawing only for GTK and
Apple. [print.patch](../../../prototypes/wpe-webgpu/print.patch) adds
`webkit_web_view_print_to_pdf()`, which lays out the main frame for a paper size
and draws all its pages with Skia, and the signal `print-requested` for
`window.print()`. Browser links to the system's WPE WebKit, so
[print.rs](../../../src/engine/print.rs) finds the functions with `dlsym` when it
prints. With an engine without the patch, printing fails with a notice.

`PreparePrint` of the desktop portal asks for the paper first, because the page
layout depends on it. `Print` then sends the PDF with the token of that answer.

## Pages that blur an element while they unload

WebKit reports a blur in a callback that uses the page. When a `pagehide` handler
blurs the focused element, that callback ran after `WebPage::close()` had cleared
the page, and the page process crashed.
[blur-after-close.patch](../../../prototypes/wpe-webgpu/blur-after-close.patch)
drops the recorded element in `close()`.
[The check](../../../scripts/unload_blur_check.py) closes such a tab, lets another
sleep, and requires that both page processes stay alive.

## Positioned frames in a zoomed page

The desktop text scale is the page zoom. With a zoom other than 1, WebKit marked a
new frame for layout from its first style, before the frame was in the render tree.
Its insertion then did not mark the ancestors, so a frame that a script added with
`position: absolute` stayed 0x0. Stripe's 3-D Secure window showed this as a white
box in place of the bank page.
[zoomed-positioned-frame.patch](../../../prototypes/wpe-webgpu/zoomed-positioned-frame.patch)
marks the frame only when it is in the tree.
[The check](../../../scripts/zoomed_frame_check.py) measures such a frame at the text
scale 1.35.

A frame of another site gets an IndexedDB database that lives only in memory. WebKit
refused a `Blob` for such a database only in private sessions. In a normal session it wrote
the blob file `1.blob` to the working directory of the network process, which was the
release folder on aso. An extra file there fails the health check and blocks an activation.
[third-party-frame-blobs.patch](../../../prototypes/wpe-webgpu/third-party-frame-blobs.patch)
refuses the blob for these frames too, and other values still work.
[The check](../../../scripts/frame_blob_check.py) stores both from such a frame.

## Site data after a restart

WebKit saves cookies with an end date and `localStorage` itself, in the data directory of the
session. It keeps the rest in memory, so Browser saves it:

- [session_cookies.rs](../../../src/engine/session_cookies.rs) writes the cookies without an end
  date to `session-cookies.json`. systemd stops the network process together with Browser, and a
  new network process has no cookies. A marker cookie, `session-cookies.invalid`, shows which
  process answers, so that an empty answer never replaces the file.
- [session_storage.rs](../../../src/engine/session_storage.rs) saves the `sessionStorage` of each
  tab with the tab in `session.sqlite`. WebKit has no public functions for this.
  [session-storage.patch](../../../prototypes/wpe-webgpu/session-storage.patch) adds a signal and
  the functions to read and restore the data. Browser restores it before the first load.

Browser reads the `sessionStorage` 0.5 s after a change, so a stop can lose the last moment.
[The check](../../../scripts/site_data_check.py) stops and kills Browser and compares what the
site gets.

## Looping video

To loop without a gap, WebKit sends a seek to the pipeline when a looping video starts. It sent
the seek from a helper thread, which held the lock of the pipeline and waited for the main thread.
If the video moved into view at that moment, the main thread waited for the same lock, and all
pages in that process stopped. Amazon product pages did this.
[looping-video.patch](../../../prototypes/wpe-webgpu/looping-video.patch) is a backport of WebKit
330010@main and 330151@main, which send the seek from the main thread. Remove it with an engine
that contains both. [The check](../../../scripts/video_loop_check.py) starts 40 such videos.

## Service worker updates and cookies

One second after a navigation, WebKit asks the site for a new version of its service worker. It did
not mark this request as same-site, so libsoup sent no cookies with it. A site that keeps the
session in a cookie can answer with a new, empty session, which replaces the sign-in. Sentry did
this, and each sign-in ended after about a second.
[service-worker-update-cookies.patch](../../../prototypes/wpe-webgpu/service-worker-update-cookies.patch)
marks the request. Remove it with an engine that does the same. The Agent package has no engine
files and uses the one of the system, so it still has this fault.
[The check](../../../scripts/service_worker_cookie_check.py) reads the cookies of each such request.

## Accessibility bridge and closed pages

The first page (a WPE toplevel) is older than the ATK bridge, which starts with it. It gets its
accessible object only when a client asks. WPE removed a closed toplevel from its list only when
that object existed, so the first client after the first page closed got a freed pointer and
Browser crashed.
[closed-toplevel-accessible.patch](../../../prototypes/wpe-webgpu/closed-toplevel-accessible.patch)
always removes it. Remove the patch with an engine that does the same.
[The check](../../../scripts/accessibility_check.py) closes the first page before it connects.

## Microphone and camera

WebKit sends `permission-request` when a page calls `getUserMedia()`, one
request at a time for each page, and denies what nobody answers.
[media_permission.rs](../../../src/engine/media_permission.rs) passes the
request to the window, which keeps it in the state of its tab. Dropping it, on
navigation, sleep or close, denies it. WebKit remembers an answer until the page
is loaded again.

Capture runs in the web process through GStreamer: `v4l2src` for cameras and
`pulsesrc` for microphones. WebKit's sandbox gives that process the video
devices that existed when it started. WPE does not use the Camera portal.

Calls need an engine built with WebRTC and LibRice
([build](../../../prototypes/wpe-webgpu/README.md#webrtc)). LibRice moves the
sockets to the network process, because the web process has no network. The host
needs the GStreamer elements `webrtcbin`, `opusenc` and `vp8enc`
(`gst-plugins-bad`, `gst-plugins-base`, `gst-plugins-good`).

Upstream opens UDP sockets and TCP listeners on every network interface, gives
their addresses to every page, and leaks the sockets of a closed connection.
[call-addresses.patch](../../../prototypes/wpe-webgpu/call-addresses.patch)
changes that. A connection uses only the addresses of the default route and has
no TCP listener. `RTCController` decides if a page sees local addresses: only
after **Allow**. Without it, the page gets only the candidates of its STUN and
TURN servers, because this backend has no mDNS names. So two pages in one local
network cannot connect without **Allow** or such a server. A page with an open
connection does not go into the back/forward cache: the GStreamer backend cannot
suspend a connection, and its sockets would stay open.

## GPU features and video

WebKit's defaults already enable hardware acceleration, accelerated compositing, accelerated 2D canvas and WebGL/WebGL2; `src/engine.rs` sets no `Settings`. `cargo run --example features -- <words>` lists WebKit's runtime features with their state.

The browser leaves WebGPU at the WebKit default. Arch's `wpewebkit` 2.54.3 reports `WebGPU` as unstable and disabled by default. The GPU check verifies that `navigator.gpu` is absent in this configuration; it does not test an enabled adapter.

Commit `820d9eb` records a separate test with WebGPU enabled: `navigator.gpu` appeared, but `requestAdapter()` did not complete during the test. That commit reports that the package linked no WebGPU backend. The presence of the flag alone does not establish that a site can use WebGPU.

Video plays through GStreamer. `gst-plugins-good` is required: without its `autoaudiosink`, the page process aborts when a page starts media, as a public Reddit post did on agent-server. Hardware decode needs `gst-plugin-va`: its `vah264dec`, `vavp9dec` and `vaav1dec` have rank primary+1 and win over software decoders. Without it, VP9 and AV1 fall back to software and High-profile H.264 does not play at all (`openh264dec` decodes only constrained baseline). GStreamer's Vulkan decoders have rank none and are never picked. VP9 720p30 costs the web process 4.4% of one core with VA, 12.6% in software.

## Checks

See [tests asserting the browser spec](../../specs/browser.md#tests-asserting-this-spec)
for coverage. The smoke seat uses nested niri because cage has no implicit
pointer grab for drags outside the page. GPU video fixtures are served with
byte ranges, which MP4 playback needs.
