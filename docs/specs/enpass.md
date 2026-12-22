# Enpass sign-in and autofill

Sign in with a passkey or fill a saved username and password through the
running `enpass-gui` app. The browser connects directly to the app's socket at `$XDG_STATE_HOME/enpass-gui/socket` (default `~/.local/state/enpass-gui/socket`).
Browser source: `src/enpass.rs`, `src/engine.rs`, `src/browser/logins.rs` and
`assets/enpass/`. See the
[engine wiki](../wiki/systems/engine.md#enpass-view-and-message-routing) for
browser integration and the Enpass app specs below for the socket contracts.

## What it must do

### Browser API and approval

- [x] Verify the installed browser once per executable path and primary vault. Compare **Browser code** in the native browser UI with the code in Enpass, then select **Pair and fill** or **Pair and sign in**. Only successful pairing counts. Matching-site manual password fills and passkey sign-ins share that pairing across vault locks and app or browser restarts. A different path or primary vault needs its own approval.
- [ ] Generate the eight hexadecimal digits once per browser process, never from page data. Never send the code to the page or write it to logs or traces.
- [x] Show the same **Browser code** as the password picker beside the committed origin in the native passkey sign-in chooser. Only after the user selects Enpass, send `{"type":"picker_get","code":"<Browser code>","request":<original get object>}`. Keep `"type":"get"` inside `request`. USB requests and passkey creation keep their original format without the code.
- [x] After pairing, selecting a native account row authorizes one matching password fill. Choosing Enpass in the native sign-in chooser authorizes one sign-in without a second approval if exactly one passkey matches. Require account selection for multiple matches. Unlock a locked vault, repeat required user verification if it is stale, and require **Save** for registration. Ordinary `password` and `get` clients still need Enpass approval.
- [x] For explicit top-frame WebAuthn sign-in, show the committed origin in a native chooser over the requesting Browser window, not in a separate window. Escape, switching tabs or navigating away dismisses the chooser. Send the request only to the selected provider: Enpass or a USB security key. Dismissal must not try another provider. For registration, offer the same choice unless the site requires one attachment.
- [x] Register ES256 passkeys in Enpass (`platform`) or on a compatible USB key (`cross-platform`). Bind the creation challenge to the committed origin, honor excluded credentials, resident key and user verification requirements, and report the selected attachment and transport. Enpass retains its own unlock and Save approval.
- [x] Report a user-verifying platform authenticator only when the local Enpass listener is reachable from an eligible document. Probing must not request any account or open a prompt.
- [x] For conditional sign-in, wait without opening a dialog or consuming an approval slot. On fields with a final `webauthn` autocomplete token, expose **Use a passkey** in the native field picker. Only a selection for the current document, query and pending request starts the provider chooser. An explicit request can replace a pending conditional request.
- [x] USB uses the system `libfido2` library for CTAP assertions and `/usr/bin/zenity` for native prompts. Require user presence and respect required user verification. For required verification on a key with a configured PIN and no built-in verification, request the PIN before the first assertion. Require the signed user verification flag even with a PIN. A PIN stays outside the page and browser process. Do not change device permissions. Legacy AppID and Google acceptance are not covered.
- [x] A locked Enpass vault requires unlock before pairing. Denying pairing returns `NotAllowedError` without a verified assertion. After approval, the relying party must verify both the first and repeat sign-ins with the selected credential.
- [ ] When the user selects Enpass and it is not running, sign-in rejects with `NotAllowedError` without a successful verification. The `no-enpass` fixture cancels the chooser instead of selecting Enpass. The browser does not launch Enpass or fall back to native WebAuthn.

### Passkey request ownership and lifecycle

- [x] The browser derives the origin from the view's committed URI, not page-supplied origin data. The isolated world's document origin must equal that committed origin. An opaque or mismatched origin cannot request approval. The approval prompt shows the calling page's origin, including a popup on a different origin from its opener (`enpass_check.py`: `approve-prompt`, `popup-ready`, `popup-prompt`, `sandbox-ready`, `sandbox-rejected`, `sandbox-no-prompt`; `enpass.rs`: `validates_page_request_and_uses_browser_origin`, `serializes_supported_origins`, `rejects_opaque_and_mismatched_document_origins`).
- [ ] The native bridge is available only in the isolated `enpass` script world. The browser injects both the bridge and the page API in the top frame only. Subframes and stale documents cannot submit requests.
- [x] A second request in the same document must not replace the pending request (`inject.test.js`: `a concurrent get rejects without affecting the first request`; `bridge.test.js`: `only the first request is forwarded, and duplicate requests never produce additional replies`).
- [ ] The native handler must also allow only one pending request per view.
- [x] The browser permits at most two pending passkey requests across all views. A third request rejects with `NotAllowedError`; cancellation frees capacity for a retry (`enpass_check.py`: `cap-first-prompt`, `cap-second-waiting`, `cap-third-rejected`, `cap-second-prompt`, `cap-no-third-prompt`, `cap-retry-prompt`, `cap-retry-prompt-closed`; `engine.rs`: `passkey_slots_limit_and_release`).
- [x] Accept a challenge of 16–4096 bytes, at most 64 credential IDs of at most 1024 bytes each, a relying-party ID of at most 253 characters, and a serialized bridge message of at most 64 KiB. Reject requests outside these limits before contacting Enpass (`bridge.test.js`: `out-of-bounds requests reply not_allowed without contacting native WebKit`, `the exact field limits are accepted within the total message budget`, `the total serialized message limit is measured in UTF-8 bytes`; `enpass.rs`: `enforces_challenge_and_credential_byte_limits`, `enforces_rp_id_and_serialized_message_limits`).
- [x] A passkey result keeps its reply type however long the user takes. WebKit replaces the context it uses to read a held script-message reply after 10 s idle, which empties the reply. So the native handler acknowledges a passkey message at once and delivers the result into the requesting document's isolated-world bridge (`passkey_reply_fixture.rs`: `passkey_replies_keep_their_type_after_webkit_releases_its_idle_context`, denial and approval after 0 s and 11 s, ignored WPE fixture).
- [x] Keep `not_allowed` and `cancelled` distinct in the native bridge replies. Both produce `NotAllowedError` without fallback if no page abort has already settled the request (`bridge.test.js`: `native not_allowed is forwarded unchanged and the next request can proceed`, `native cancelled is forwarded unchanged and the next request can proceed`; `inject.test.js`: `not_allowed rejects with NotAllowedError without falling back`, `cancelled rejects with NotAllowedError without falling back`, `a page abort before handling native cancellation takes precedence`).
- [x] Aborting an active request rejects with `AbortError` and dismisses its Enpass approval prompt (`enpass_check.py`: `abort-ready`, `abort-prompt`, `aborted`, `abort-prompt-closed`).
- [x] Navigating away cancels the pending request and dismisses the prompt (`enpass_check.py`: `navigate-prompt`, `navigated`, `navigate-prompt-closed`).
- [x] Closing the requesting view cancels the pending request and dismisses its prompt, including when the requesting view is a popup (`enpass_check.py`: `popup-closed`, `close-prompt-closed`).

### Address fill

- [ ] In the active, non-private desktop Browser tab, show the Enpass button on focused, visible, writable street, city and ZIP inputs in a supported top-frame Mistral-style form. Require a committed HTTPS origin or `http://localhost`. Allow manual address fill in visible desktop Agent-container tabs, without enabling automatic password fill. Exclude the standalone Agent browser and automation.
- [x] Only a trusted click on the field button may open **Enpass address** and request an identity. Show the **Browser code** and **Waiting for Enpass…** while the request is pending. Accept a direct address reply from paired Enpass without a separate approval step. Enpass handles setup or identity selection when needed (`inline.test.js`, private Browser seat with synthetic `picker_address` reply).
- [x] Fill only the returned identity’s street, city, ZIP, country and state in the original form controls. Leave nonempty text inputs unchanged. Country and state may replace an existing selection when a matching enabled option exists. Do not fill a gift code, submit the form, or store an address profile in Browser (`address.test.js`, `address_fill_matches_mistral_controls_and_consumes_one_click`, private seat with synthetic `picker_address` reply).
- [ ] Accept a reply only once, for the same origin, document and click. Cancel a pending fill when the popup or tab closes, navigation starts, or another query replaces it. Do not fill replacement controls.
- [x] Close the popup after a successful fill. Show distinct messages for denial, no saved address, no fields filled, and a request or connection error (private seat with synthetic success, `denied`, `no_credential`, empty address and `error` replies).

### Username and password autofill

- [x] On a focused, visible sign-in page in a normal full-browser tab, automatically fill one empty username and current-password pair for a single exact origin match from an unlocked, paired Enpass vault. A configured PIN does not disable filling while unlocked. Leave submission to the user. Never overwrite typing or fill replaced fields, a different document, a private window, automation or Agent tabs (`logins_check.py::check_automatic`, `fill.test.js`).

- [x] When a sign-in email, username, or password field in an eligible top-frame document receives focus, show the Enpass GUI app mark (white E and violet dot) inside the field, with 8 CSS pixels between the mark and the right edge when space permits. This includes fields inside open shadow roots and modal dialogs. A screenshot must demonstrate the focused field and its icon.
- [x] A trusted click on the in-field icon opens the existing native account picker. Page-script clicks must not open it.
- [x] Open the native list, including **Use a passkey** when available, directly below the field that opened it. If there is not enough room below, open it just above the field. Keep the address-bar key's picker at the right below the toolbar.
- [x] On a combined sign-in form, selecting an account from the username or email field fills both original fields. Keep the picker anchored to the clicked field. Do not pair it with a new password, a different form or a replacement field (`logins_check.py::check_combined`).
- [x] For a username or email step without a matching password field, use the metadata-only `logins` request. Selecting an account fills the targeted field without pairing, displaying a pairing code, or requesting a password.
- [x] For a manual password step, only a native account row selection may request its password. Before filling, validate that the exact targeted field still belongs to the same document and remains eligible. Apply the same exact-target and same-document validation to username and email fills. Never submit the form.

- [x] Show a key icon in the address field for a committed HTTPS origin or `http://localhost`. Do not show it for other HTTP origins (`logins_check.py`, both modes: `check_key`, with `key-hidden-on-insecure-origin` and `key-visible-on-localhost`; `enpass.rs`: `serializes_supported_origins`).
- [x] Open the native account picker when the user clicks the key. For the toolbar or an inline password step, use `picker_logins` with the committed origin, exact document ID, and an eight-digit hexadecimal comparison code generated once per browser process. Display the code in the picker while listing accounts and during password retrieval. Show a status when Enpass is locked; when the browser window becomes active again, repeat the same non-interactive lookup for that open locked picker, without an unlock or password request (`logins_check.py` real Enpass: `unlocked-return`); when no socket is reachable, show `Cannot connect to Enpass`; and for a failed query, protocol error, or explicit error reply, show `Cannot load Enpass logins` (`logins_check.py --fake`: `error`, `no-connection`). Do not claim Enpass process state from socket or query failure.
- [x] Enpass matches an item when its saved host equals the page host or is a parent domain of it; a login saved for `example.com` is offered on `login.example.com`, but one saved for `login.example.com` is not offered on `example.com`. It ignores ports and excludes public suffixes, with a local-test exception for `localhost`. The [Enpass login matching spec](../../../enpass/docs/specs/browser-logins.md#origin-and-item-matching) defines the full rule and lists its tests.
- [x] Keep the returned picker ticket in the engine, bound to the particular login operation, origin and exact document. A native row selection can consume it once for an account in that list, using `picker_fill` with the same origin and document. Do not expose it to the renderer, CLI, or logs. Never fall back to `password` if the picker request fails. Fill only after a successful password reply.
- [x] Fill only the requesting top-frame document, from the isolated world. Fill a visible, enabled, writable password field and, if available, its preceding username field in the same form. Send `input` and `change` events (`logins_check.py`, both modes: `filled`; `fill.test.js`: `fills the visible password and nearest preceding username in its form`, `does not send credentials to a different document, origin or frame`, `fills a standalone password without choosing an unrelated text input`, `does not fill a read-only password`).
- [x] Escape, a click outside the picker, or navigation closes the picker and cancels a pending fill. A replacement document must not receive the old credentials (`logins_check.py`, `--fake`: `escape-closed`, `outside-closed`, `navigation-closed`, `new-document-unfilled`; `check_cancellation` also checks that the browser closes the socket).
- [x] Redact account metadata in Debug output and keep the password out of browser logs (`enpass.rs`: `decodes_login_list_without_exposing_metadata_in_debug`; `logins_check.py`, both modes: `check_filled_page` checks that the fixture password is absent from the debug-level app log).

### Agent-requested exact-account autofill

- [x] On desktop Browser, list `enpass_fill` only when the installed `browser-cli` sends a signed `capabilities` request. For each fill, require a separate [Pi authorization](browser.md#signed-requests) for `enpass_fill`, the tab ID, the nonempty current Browser instance and the exact origin/username argument. Both requests require Enpass to confirm the live CLI executable from outside the Browser trust namespace.
- [x] A fill request must specify one non-private Agent-panel tab, its exact committed origin, and one exact username. Reject a missing, navigating, ineligible, or mismatched document before requesting credentials from Enpass. The CLI verification request does not request credentials.
- [x] Before sending `agent_fill_v2`, require exactly one visible, enabled, writable password field in the top-frame document. On approval, revalidate the same document, exact password field, and any associated username field. Reject new, replaced, hidden, or ambiguous targets.
- [ ] Enpass permits `agent_fill_v2` only after a successful manual password selection in the current browser process since unlock. Vault lock or browser exit ends this grant. Saved pairing or passkey sign-in alone does not grant CLI access.
- [x] Require an exact account and origin match in the unlocked vault against the selected tab’s committed URL (scheme, host and effective port). The caller’s origin is a constraint, not the source of the lookup. Only a successful password reply for the requested username may fill. Do not use the native picker, simulate its actions, or fall back to another request.
- [ ] Permit only one pending fill operation per tab. Navigation, tab closure, a full CLI socket close, or CLI process exit cancels the pending fill; apply a 65-second browser timeout. Do not submit the form or return credential or field contents to the CLI or browser logs.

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

### Delegated fill

- VERIFIED on aso, 2026-12-20 UTC: installed Browser `c437c0c`, CLI `8ebffd7`, Enpass `b603640`, isolated Lavapipe seat and synthetic vault. The installed CLI discovered `enpass-fill`. A Pi-signed non-CLI peer could neither discover nor dispatch it. [`agent_fill_check.py`](../../scripts/agent_fill_check.py) ran before and after native pairing and manual password selection. Before the grant, Enpass denied the request. After the grant, a fresh Agent tab at `http://localhost:42077` rejected a caller claiming port 45657, a saved account on another site and one saved at the default port. The exact account changed the fixture from `Waiting` to `Exact synthetic fill` without submission. A separate numeric `--tab` check passed on `/next.html`.
- VERIFIED in `agent_fill_cancels_on_same_origin_navigation` with headless WebKit and a synthetic provider: a mismatched origin caused no credential request. A same-origin reload while the reply was pending closed the provider connection, returned `unavailable` and left the new field empty. This test used the isolated HTML fixture without WebKit’s child sandbox because the nested resolver mount failed. Installed Browser tests retained the sandbox. `assets/enpass/fill.test.js` checks field replacement, ambiguity, frame and document changes. Pending navigation timing, lock revocation and the full timeout were not exercised on the installed seat.

- VERIFIED at `330ce1b0`: `src/enpass.rs` (`encodes_and_decodes_protocol_frames`, `registration_binds_origin_and_create_hash_and_rejects_invalid_ids`) and `src/bin/browser-security-key.rs` (`reads_the_committed_origin_shape`, `sign_in_requires_an_eight_digit_hex_code`) cover the `picker_get` envelope, native comparison text, code validation and unchanged registration.

- `src/engine.rs` and `src/browser/logins.rs` (`inline_login_bounds_*`, `b464fcd8`) — zoom, clipping, invalid or invisible fields, and conversion to window coordinates for inline requests only. These checks do not establish rendered placement.

### Persistent pairing and field placement

- VERIFIED on 2026-12-21: `scripts/enpass_check.py` at `80b4905` passed 65 checks with installed Browser `8dbd4db` and Enpass `f10f68f`, which shows every passkey sign-in in its own `enpass-gui-passkey` dialog. The dialog was centered over Browser and closed on denial, abort, navigation and popup closure. The check needs Enpass `f10f68f` or later. It does not cover PIN lock, or approval by Enter and denial by Escape.
- VERIFIED on 2026-12-13: `scripts/enpass_check.py` at `82353036` passed 61 checks with the release apps, a temporary vault and local relying parties (`target/seat-enpass-8235/`). Unlock and matching codes preceded the first decision. Denial produced no assertion. Abort, navigation, popup closure, opaque origins and the two-request limit were checked before pairing.
- VERIFIED: after **Pair and sign in**, the relying party verified the same credential twice with only one pairing approval. After both apps restarted and the vault was unlocked, **Save** registered a different credential. The relying party verified that new credential after **Use a passkey** and **Enpass**, without a second pairing prompt.
- VERIFIED: the Enpass tests `pairing_from_a_passkey_also_covers_a_selected_password`, `paired_picker_survives_lock_but_old_tickets_do_not`, `pairing_survives_peer_replacement_but_not_a_vault_or_installation_change` and `pair_once_then_require_only_ambiguous_choice_or_stale_verification` cover cross-method use, lock, changed identity and further prompts. See the Enpass [login](../../../enpass/docs/specs/browser-logins.md) and [passkey](../../../enpass/docs/specs/browser-passkey-login.md) specs.
- VERIFIED: `scripts/logins_check.py --fake` passed 36 checks (`target/seat-logins-4028/`). The rendered list aligned below the Email field, above a field near the bottom, and below the password field during fill. The toolbar picker stayed in its original position. The fake socket does not prove Enpass consent or authentication.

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
