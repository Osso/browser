# Enpass sign-in and autofill

Sign in with a passkey or fill a saved username and password through the
running `enpass-gui` app. The browser connects directly to the app's socket at `$XDG_STATE_HOME/enpass-gui/socket` (default `~/.local/state/enpass-gui/socket`).
Browser source: `src/enpass.rs`, `src/engine.rs`, `src/browser/logins.rs` and
`assets/enpass/`. See the
[engine wiki](../wiki/systems/engine.md#enpass-view-and-message-routing) for
browser integration and the Enpass app specs below for the socket contracts.

## What it must do

### Browser API and approval

- [ ] Verify the installed browser once per executable path and primary vault. Compare **Browser code** in the native browser UI with the code in Enpass, then select **Pair and fill** or **Pair and sign in**. Only successful pairing counts. Matching-site manual password fills and passkey sign-ins share that pairing across vault locks and app or browser restarts. A different path or primary vault needs its own approval.
- [ ] Generate the eight hexadecimal digits once per browser process, never from page data. Never send the code to the page or write it to logs or traces.
- [x] Show the same **Browser code** as the password picker beside the committed origin in the native passkey sign-in chooser. Only after the user selects Enpass, send `{"type":"picker_get","code":"<Browser code>","request":<original get object>}`. Keep `"type":"get"` inside `request`. USB requests and passkey creation keep their original format without the code.
- [ ] After pairing, selecting a native account row authorizes one matching password fill. Choosing Enpass in the native sign-in chooser authorizes one sign-in without a second approval if exactly one passkey matches. Require account selection for multiple matches. Unlock a locked vault, repeat required user verification if it is stale, and require **Save** for registration. Ordinary `password` and `get` clients still need Enpass approval.
- [x] For explicit top-frame WebAuthn sign-in, show the committed origin in a native chooser. Send the request only to the selected provider: Enpass or a USB security key. Dismissal must not try another provider. For registration, offer the same choice unless the site requires one attachment.
- [x] Register ES256 passkeys in Enpass (`platform`) or on a compatible USB key (`cross-platform`). Bind the creation challenge to the committed origin, honor excluded credentials, resident key and user verification requirements, and report the selected attachment and transport. Enpass retains its own unlock and Save approval.
- [x] Report a user-verifying platform authenticator only when the local Enpass listener is reachable from an eligible document. Probing must not request any account or open a prompt.
- [x] For conditional sign-in, wait without opening a dialog or consuming an approval slot. On fields with a final `webauthn` autocomplete token, expose **Use a passkey** in the native field picker. Only a selection for the current document, query and pending request starts the provider chooser. An explicit request can replace a pending conditional request.
- [x] USB uses the system `libfido2` library for CTAP assertions and `/usr/bin/zenity` for native prompts. Require user presence and respect required user verification. For required verification on a key with a configured PIN and no built-in verification, request the PIN before the first assertion. Require the signed user verification flag even with a PIN. A PIN stays outside the page and browser process. Do not change device permissions. Legacy AppID and Google acceptance are not covered.
- [ ] A locked Enpass vault requires unlock before pairing. Denying pairing returns `NotAllowedError` without a verified assertion. After approval, the relying party must verify both the first and repeat sign-ins with the selected credential.
- [ ] When the user selects Enpass and it is not running, sign-in rejects with `NotAllowedError` without a successful verification. The `no-enpass` fixture cancels the chooser instead of selecting Enpass. The browser does not launch Enpass or fall back to native WebAuthn.

### Passkey request ownership and lifecycle

- [x] The browser derives the origin from the view's committed URI, not page-supplied origin data. The isolated world's document origin must equal that committed origin. An opaque or mismatched origin cannot request approval. The approval prompt shows the calling page's origin, including a popup on a different origin from its opener (`enpass_check.py`: `approve-prompt`, `popup-ready`, `popup-prompt`, `sandbox-ready`, `sandbox-rejected`, `sandbox-no-prompt`; `enpass.rs`: `validates_page_request_and_uses_browser_origin`, `serializes_supported_origins`, `rejects_opaque_and_mismatched_document_origins`).
- [ ] The native bridge is available only in the isolated `enpass` script world. The browser injects both the bridge and the page API in the top frame only. Subframes and stale documents cannot submit requests.
- [x] A second request in the same document must not replace the pending request (`inject.test.js`: `a concurrent get rejects without affecting the first request`; `bridge.test.js`: `only the first request is forwarded, and duplicate requests never produce additional replies`).
- [ ] The native handler must also allow only one pending request per view.
- [x] The browser permits at most two pending passkey requests across all views. A third request rejects with `NotAllowedError`; cancellation frees capacity for a retry (`enpass_check.py`: `cap-first-prompt`, `cap-second-waiting`, `cap-third-rejected`, `cap-second-prompt`, `cap-no-third-prompt`, `cap-retry-prompt`, `cap-retry-prompt-closed`; `engine.rs`: `passkey_slots_limit_and_release`).
- [x] Accept a challenge of 16–4096 bytes, at most 64 credential IDs of at most 1024 bytes each, a relying-party ID of at most 253 characters, and a serialized bridge message of at most 64 KiB. Reject requests outside these limits before contacting Enpass (`bridge.test.js`: `out-of-bounds requests reply not_allowed without contacting native WebKit`, `the exact field limits are accepted within the total message budget`, `the total serialized message limit is measured in UTF-8 bytes`; `enpass.rs`: `enforces_challenge_and_credential_byte_limits`, `enforces_rp_id_and_serialized_message_limits`).
- [x] Keep `not_allowed` and `cancelled` distinct in the native bridge replies. Both produce `NotAllowedError` without fallback if no page abort has already settled the request (`bridge.test.js`: `native not_allowed is forwarded unchanged and the next request can proceed`, `native cancelled is forwarded unchanged and the next request can proceed`; `inject.test.js`: `not_allowed rejects with NotAllowedError without falling back`, `cancelled rejects with NotAllowedError without falling back`, `a page abort before handling native cancellation takes precedence`).
- [x] Aborting an active request rejects with `AbortError` and dismisses its Enpass approval prompt (`enpass_check.py`: `abort-ready`, `abort-prompt`, `aborted`, `abort-prompt-closed`).
- [x] Navigating away cancels the pending request and dismisses the prompt (`enpass_check.py`: `navigate-prompt`, `navigated`, `navigate-prompt-closed`).
- [x] Closing the requesting view cancels the pending request and dismisses its prompt, including when the requesting view is a popup (`enpass_check.py`: `popup-closed`, `close-prompt-closed`).

### Username and password autofill

- [x] When a sign-in email, username, or password field in an eligible top-frame document receives focus, show the Enpass GUI app mark (white E and violet dot) inside the field. This includes fields inside open shadow roots and modal dialogs. A screenshot must demonstrate the focused field and its icon.
- [x] A trusted click on the in-field icon opens the existing native account picker. Page-script clicks must not open it.
- [ ] Open the native list, including **Use a passkey** when available, directly below the field that opened it. If there is not enough room below, open it just above the field. Keep the address-bar key's picker at the right below the toolbar.
- [x] For a username or email step, use the metadata-only `logins` request. Selecting an account fills the targeted field without pairing, displaying a pairing code, or requesting a password.
- [x] For a manual password step, only a native account row selection may request its password. Before filling, validate that the exact targeted field still belongs to the same document and remains eligible. Apply the same exact-target and same-document validation to username and email fills. Never submit the form.

- [x] Show a key icon in the address field for a committed HTTPS origin or `http://localhost`. Do not show it for other HTTP origins (`logins_check.py`, both modes: `check_key`, with `key-hidden-on-insecure-origin` and `key-visible-on-localhost`; `enpass.rs`: `serializes_supported_origins`).
- [x] Open the native account picker when the user clicks the key. For the toolbar or an inline password step, use `picker_logins` with the committed origin, exact document ID, and an eight-digit hexadecimal comparison code generated once per browser process. Display the code in the picker while listing accounts and during password retrieval. Show a status when Enpass is locked; when no socket is reachable, show `Cannot connect to Enpass`; and for a failed query, protocol error, or explicit error reply, show `Cannot load Enpass logins` (`logins_check.py --fake`: `error`, `no-connection`). Do not claim Enpass process state from socket or query failure.
- [x] Enpass matches an item when its saved host equals the page host or is a parent domain of it; a login saved for `example.com` is offered on `login.example.com`, but one saved for `login.example.com` is not offered on `example.com`. It ignores ports and excludes public suffixes, with a local-test exception for `localhost`. The [Enpass login matching spec](../../../enpass/docs/specs/browser-logins.md#origin-and-item-matching) defines the full rule and lists its tests.
- [x] Keep the returned picker ticket in the engine, bound to the particular login operation, origin and exact document. A native row selection can consume it once for an account in that list, using `picker_fill` with the same origin and document. Do not expose it to the renderer, CLI, or logs. Never fall back to `password` if the picker request fails. Fill only after a successful password reply.
- [x] Fill only the requesting top-frame document, from the isolated world. Fill a visible, enabled, writable password field and, if available, its preceding username field in the same form. Send `input` and `change` events (`logins_check.py`, both modes: `filled`; `fill.test.js`: `fills the visible password and nearest preceding username in its form`, `does not send credentials to a different document, origin or frame`, `fills a standalone password without choosing an unrelated text input`, `does not fill a read-only password`).
- [x] Escape, a click outside the picker, or navigation closes the picker and cancels a pending fill. A replacement document must not receive the old credentials (`logins_check.py`, `--fake`: `escape-closed`, `outside-closed`, `navigation-closed`, `new-document-unfilled`; `check_cancellation` also checks that the browser closes the socket).
- [x] Redact account metadata in Debug output and keep the password out of browser logs (`enpass.rs`: `decodes_login_list_without_exposing_metadata_in_debug`; `logins_check.py`, both modes: `check_filled_page` checks that the fixture password is absent from the debug-level app log).

### Agent-requested exact-account autofill

**Blocked (known gap, user decision 2026-12-09):** `browser-cli enpass-fill` is always refused with "Enpass fill denied". Since `51dc6e6`, the browser runs inside the bwrap trust namespace ([browser spec](browser.md)). Inside it, the caller check in `src/shared_cli_peer.rs` cannot read `/proc/<caller>/exe` (EACCES), so it can never confirm the installed `browser-cli` and fails closed. The refusal is kept on purpose; do not relax the caller check. Lifting the block needs a design that verifies the caller outside the namespace.

- [ ] An authenticated CLI request must specify one ordinary non-private tab, its exact committed origin, and one exact username. Reject a missing, navigating, ineligible, or mismatched document without contacting Enpass.
- [ ] Before sending `agent_fill`, require exactly one visible, enabled, writable password field in the top-frame document. On approval, revalidate the same document, exact password field, and any associated username field. Reject new, replaced, hidden, or ambiguous targets.
- [ ] Enpass permits `agent_fill` only after a successful manual password selection in the current browser process since unlock. Vault lock or browser exit ends this grant. Saved pairing or passkey sign-in alone does not grant CLI access.
- [ ] Require an exact account and origin match in the unlocked vault. Only a successful password reply for the requested username may fill. Do not use the native picker, simulate its actions, or fall back to another request.
- [ ] Permit only one pending fill operation per tab. A navigation, tab closure, or CLI caller disconnection cancels the pending Enpass connection; apply a 65-second browser timeout. Do not submit the form or return credential or field contents to the CLI or browser logs.

## How it works

- [Engine: Enpass view and message routing](../wiki/systems/engine.md#enpass-view-and-message-routing)
- [Enpass app: browser passkey sign-in protocol](../../../enpass/docs/specs/browser-passkey-login.md#protocol-extension--app)
- [Enpass app: native browser picker](../../../enpass/docs/specs/browser-logins.md#native-browser-picker) and [delegated CLI filling](../../../enpass/docs/specs/browser-logins.md#delegated-browser-cli-filling)

## Implementation inventory

- `src/enpass.rs` — request validation, cancellable Enpass socket client and redacted login results
- `src/security_key.rs`, `src/bin/browser-security-key.rs` — provider selection and native passkey chooser
- `src/engine/cli_page.rs` — exact-account agent request lifecycle
- `src/engine.rs` — content manager, committed document ownership, request lifecycle and isolated fill dispatch
- `src/browser.rs`, `src/browser/logins.rs`, `src/browser/toolbar.rs` — key icon, account picker, and routing between the picker and the engine
- `assets/enpass/inject.js` — page-side WebAuthn sign-in API
- `assets/enpass/bridge.js` — isolated-world passkey bridge
- `assets/enpass/inline.js` — field icon and inline picker requests
- `assets/enpass/fill.js` — isolated-world username and password fill

## Tests asserting this spec

- VERIFIED at `330ce1b0`: `src/enpass.rs` (`encodes_and_decodes_protocol_frames`, `registration_binds_origin_and_create_hash_and_rejects_invalid_ids`) and `src/bin/browser-security-key.rs` (`reads_the_committed_origin_shape`, `sign_in_requires_an_eight_digit_hex_code`) cover the `picker_get` envelope, native comparison text, code validation and unchanged registration.

- `src/engine.rs` and `src/browser/logins.rs` (`inline_login_bounds_*`, `b464fcd8`) — zoom, clipping, invalid or invisible fields, and conversion to window coordinates for inline requests only. These checks do not establish rendered placement.

### Revised private seat

UNVERIFIED: `scripts/enpass_check.py` at `4788e3f5` uses a temporary vault and a private `browser.desktop` entry for the test binary. The expected steps are:

1. Expect no platform provider before Enpass starts. Cancel the chooser and expect `NotAllowedError` with no verified assertion.
2. Start locked Enpass, select it, unlock, and compare the origin and **Browser code** in both windows. Deny pairing and expect no verified assertion on the denial fixture's separate origin.
3. While unpaired, check abort, navigation, popup closure, opaque-origin rejection and the two-request limit against the pairing prompts.
4. Compare the codes and select **Pair and sign in**. Choose Enpass again without a second app approval. Expect the relying party to verify the seeded credential twice (`approve-verified`, `repeat-verified`).
5. Expect a platform provider now. **Save** a new platform passkey. Open the Email field list and select **Use a passkey**, then Enpass. Expect the relying party to verify the newly registered credential without another approval (`conditional-verified`).

The conditional fixture searches the field's column above or below the icon. It does not force both placements or check the toolbar, cross-method pairing or persistence after a restart.

UNVERIFIED: `scripts/logins_check.py --fake` at `cd3fd8b8` checks rendered placement separately:

1. Open the Email picker in the normal fixture and in a copy with the field near the bottom of the view. Check the list's right edge and the edge next to the field in screenshot pixels. Expect the list below the first field and above the second.
2. Select the second account in both positions. Expect only the username to fill, with no password request. Check the same selection in the shadow-root modal.
3. Open the password picker. Select the second account and check that **Filling login** stays below the field while the fake reply is pending.
4. Open the address-bar picker. Select the account at the original toolbar location and check the fill.

### Earlier evidence

- `scripts/enpass_check.py` — VERIFIED on 2026-12-13: the private seat reported no platform provider before Enpass started and a platform provider afterward. The local relying party registered a new Enpass passkey and verified sign-in with that credential through the inline picker. The test required user verification and used a temporary vault (`target/seat-enpass-76a9/`).
- `scripts/security_key_check.py` — VERIFIED on 2026-12-13: the simulated USB key registered a discoverable ES256 passkey and the local relying party verified the next assertion with that key. The seat also checked PIN before touch and cancellation (`target/seat-security_key-75f4/`). Neither seat proves acceptance by GitHub or physical hardware.
- `assets/enpass/{bridge,inject,inline}.test.js`, `src/engine.rs`, `src/enpass.rs`, `src/security_key/registration.rs` — credential options, excluded IDs, attachment, abort, bounds, document and picker binding, attestation and signed data.

- `scripts/enpass_check.py` — VERIFIED on 2026-12-01: 39 named checks passed in a private Wayland seat with the real Enpass app, a temporary vault and a local relying party (`/tmp/browser-logins-passkeys-g1myolwh/check.log`). The relying party recorded one verification, after approval, and no additional verification after denial.
- `scripts/logins_check.py` — VERIFIED on 2026-12-01: after the socket moved to the state directory, real Enpass mode recorded 10 passing checkpoints and `--fake` recorded 16 (`/tmp/enpass-sock4-real`, `/tmp/enpass-sock4-fake`); `enpass_check.py` recorded 39 (`/tmp/enpass-sock7-passkey`). The fake socket checks request contents and disconnects; it does not test the real Enpass prompt.
- `scripts/fixtures/enpass-abort.html`, `scripts/fixtures/logins-form.html` — seat fixtures for passkey cancellation and related popups, and for credential fill and isolation.
- `src/enpass.rs`, `src/engine.rs` — request validation, socket exchange, redaction, cancellation and slot accounting. VERIFIED on 2026-12-01 in the passing Rust unit run (`/tmp/browser-logins-build-2z3ry44a/test-aligned.log`).
- `assets/enpass/inject.test.js`, `assets/enpass/bridge.test.js`, `assets/enpass/fill.test.js` — page API, bridge limits and replies, and form-fill boundaries. VERIFIED on 2026-12-01: 53 JavaScript tests passed.

## Known gaps (current cycle)

- VERIFIED with the release browser and Enpass against a temporary vault: `scripts/logins_check.py` observed the same code in both windows, first pairing confirmation and a second fill without an Enpass prompt. This earlier run predates persistent pairing and does not verify pairing across restarts. An unrelated same-user client could not obtain a picker ticket or password via `picker_fill`. The fake-socket run checked the one-use ticket, exact document, and navigation cancellation. These checks do not demonstrate Google acceptance.

- VERIFIED on release `7497daa`: `scripts/logins_check.py::check_inline` passed for separate email and password pages. The fake socket recorded no password request on the email page. A separate real Enpass run in a private seat with a temporary vault verified both inline fills and the existing toolbar flow. Screenshots: `/tmp/browser-inline-release-d5ma690a/real/username-focused-key.png`, `password-focused-key.png` and `inline-enpass-approval.png`. `assets/enpass/inline.test.js` and `fill.test.js` cover untrusted clicks and stale, hidden or retyped targets.
- VERIFIED on a private seat: the installed browser passed `scripts/security_key_check.py` with a synthetic libfido2 device, including RP signature verification and cancellation before touch. `scripts/enpass_check.py` passed against the real Enpass executable with a temporary vault, including approval, denial, navigation cancellation and cross-tab limits. No physical key was used.
- To run the live Google flow from a disposable seat, use `python scripts/google_enpass_seat.py ACCOUNT`. It selects the matching entry through the native picker. Only the owner can approve the Google password and passkey requests in Enpass; the script does not enter the PIN, approve Enpass, or solve a Google challenge.
- [ ] Google acceptance is distinct from a local fixture pass. Run `python scripts/google_passkey_check.py` in the owner's graphical session. It opens a fresh ordinary browser profile at Google sign-in, connected only to the running Enpass socket. Use the field key for the username and choose Enpass for the passkey. Do not use an alternate sign-in method. The check requires both an Enpass assertion for `accounts.google.com` and arrival at the protected Google passkey settings page. It does not capture PINs, page contents, or assertions.
- [ ] Add dedicated browser checks for passkey injection boundaries, stale document rejection and the native one-pending-request-per-view rule.

## Out of scope

- Saving or editing passwords. The passkey provider retains all private keys.
