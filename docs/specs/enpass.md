# Enpass passkey sign-in

Sign in to websites with passkeys stored in Enpass via the running `enpass-gui`
app. The browser uses the app's socket directly. The
[Enpass socket protocol and app rules](../../../enpass/docs/specs/browser-passkey-login.md)
are the source of truth for the app interface. Browser source: `src/enpass.rs`,
`src/engine.rs` and `assets/enpass/`. See the
[engine wiki](../wiki/systems/engine.md#enpass-view-and-message-routing) for browser integration.

## What it must do

### Browser API and approval

- [x] WPE WebKit has no native WebAuthn support in this browser; `inject.js` supplies the passkey sign-in API (`navigator.credentials.get` and `PublicKeyCredential`). A website can complete sign-in with a valid assertion from Enpass (`enpass_check.py`: `rp-ready`, `approve-verified`).
- [x] A locked Enpass vault requires unlock before approval. An approved request succeeds at the relying party; denying a request returns `NotAllowedError` and produces no additional successful verification (`enpass_check.py`: `enpass-login`, `locked-request`, `approve-prompt`, `approve-verified`, `deny-prompt`, `denied`).
- [x] When Enpass is not running, sign-in rejects with `NotAllowedError` without a successful verification (`enpass_check.py`: `no-enpass`). The browser does not launch Enpass or fall back to native WebAuthn.

### Request ownership and lifecycle

- [x] The browser derives the origin from the view's committed URI, not page-supplied origin data; the approval prompt displays the calling page's origin, including a popup on a different origin from its opener (`enpass_check.py`: `approve-prompt`, `popup-ready`, `popup-prompt`; `enpass.rs`: `validates_page_request_and_uses_browser_origin`, `serializes_supported_origins`).
- [ ] The native bridge is available only in the isolated `enpass` script world. Both the bridge and the page API are injected in the top frame only; subframes and stale documents cannot submit requests.
- [ ] Each view can have only one pending passkey request. A second request must not replace the first.
- [x] Aborting an active request rejects with `AbortError` and dismisses its Enpass approval prompt (`enpass_check.py`: `abort-ready`, `abort-prompt`, `aborted`, `abort-prompt-closed`).
- [x] Navigating away cancels the pending request and dismisses the prompt (`enpass_check.py`: `navigate-prompt`, `navigated`, `navigate-prompt-closed`).
- [x] Closing the requesting view cancels the pending request and dismisses its prompt, including when the requesting view is a popup (`enpass_check.py`: `popup-closed`, `close-prompt-closed`).

## How it works

- [Engine: Enpass view and message routing](../wiki/systems/engine.md#enpass-view-and-message-routing)
- [Enpass app: browser passkey sign-in protocol](../../../enpass/docs/specs/browser-passkey-login.md#protocol-extension--app)

## Implementation inventory

- `src/enpass.rs` — browser-side request validation and cancellable Enpass socket client
- `src/engine.rs` — content manager, committed document ownership and request lifecycle
- `assets/enpass/inject.js` — page-side WebAuthn sign-in API
- `assets/enpass/bridge.js` — isolated-world passkey bridge

## Tests asserting this spec

- `scripts/enpass_check.py` — private nested Wayland seat with the real `enpass-gui` app, a temporary test vault and local test relying party; 19/19 named checks passed on 2026-11-30 (`/tmp/enpass-proof-final/`). The fixture server recorded one successful verification, after approval, and no additional verification after denial.
- `scripts/fixtures/enpass-abort.html` — cancellation and cross-origin popup fixture used by the seat check
- `src/enpass.rs` — 10 passing unit tests for request validation, socket exchange, error handling and cancellation (`/tmp/enpass-browser-tests.log`, 2026-11-30)

## Known gaps (current cycle)

- [ ] Username/password autofill: pending the user's design approval in the Enpass session; not implemented here.
- [ ] Real-website acceptance is UNVERIFIED. The sign-in test proves acceptance by the local fixture only.
- [ ] Add dedicated tests for top-frame and isolated-world restrictions, stale document rejection and the one-pending-request-per-view rule.

## Out of scope

- Passkey creation (`navigator.credentials.create`); this feature is sign-in only.
