//! Passkey replies through the real WebKit bridge, before and after WebKit
//! releases its idle UI-process deserialization context (10 s).
use super::page_context_menu::tests::{fixture_view_with, wait_for_load};
use super::*;
use std::time::Duration;

const PAGE: &str = r#"<!doctype html><title>ready</title><script>
function start() {
  navigator.credentials.get({ mediation: "conditional", publicKey: {
    challenge: new Uint8Array(32), rpId: "localhost", allowCredentials: [] } })
    .then((credential) => { document.title = `ok:${credential.type}:${credential.id}`; },
          (error) => { document.title = `err:${error.name}`; });
}
</script>"#;

const DENIED: &str = "err:NotAllowedError";
const APPROVED: &str = "ok:public-key:AQID";

async fn poll(mut done: impl FnMut() -> bool, what: &str) {
    for _ in 0..200 {
        if done() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Holds one conditional request for `delay`, then denies or approves it.
async fn page_result(delay: Duration, approve: bool) -> String {
    let view = fixture_view_with(&enpass_content_manager());
    let (events, _rx) = unbounded();
    let state = connect_enpass(1, &view, &Default::default(), &events, false);
    wait_for_load(&view, || view.load_html(PAGE, Some("http://localhost/"))).await;
    view.evaluate_javascript("start()", None, None, gio::Cancellable::NONE, |_| {});
    poll(
        || state.borrow().conditional.is_some(),
        "the native request",
    )
    .await;
    glib::timeout_future(delay).await;
    if approve {
        let waiting = state.borrow_mut().conditional.take().unwrap();
        (waiting.respond)(serde_json::json!({
            "type": "assertion",
            "credential_id": "AQID",
            "authenticator_data": "AAAA",
            "signature": "AAAA",
            "user_handle": null,
            "client_data_json": "e30",
            "authenticator_attachment": "platform",
        }));
    } else {
        state.borrow_mut().cancel();
    }
    poll(
        || view.title().as_deref() != Some("ready"),
        "the page result",
    )
    .await;
    view.title().unwrap().to_string()
}

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics; waits past the 10 s WebKit idle release"]
fn passkey_replies_keep_their_type_after_webkit_releases_its_idle_context() {
    glib::MainContext::default().block_on(async {
        for delay in [Duration::ZERO, Duration::from_secs(11)] {
            assert_eq!(page_result(delay, false).await, DENIED, "{delay:?}");
            assert_eq!(page_result(delay, true).await, APPROVED, "{delay:?}");
        }
    });
}

const FRAMES: &str = r#"<!doctype html><title>ready</title>
<iframe id=same srcdoc="<p>same</p>"></iframe>
<iframe id=opaque sandbox="allow-scripts" srcdoc="<script>
addEventListener('message', async () => {
  let result = 'credential';
  try {
    await navigator.credentials.get({ publicKey: {
      challenge: new Uint8Array(32), rpId: 'localhost' } });
  } catch (error) { result = 'refused'; }
  parent.postMessage(result, '*');
});
</script>"></iframe>
<script>
addEventListener("message", ({ data }) => { document.title = `opaque:${data}`; });
function start() {
  document.title = "ready";
  same.contentWindow.navigator.credentials.get({ publicKey: {
    challenge: new Uint8Array(32), rpId: "localhost" } })
    .catch((error) => { document.title = `err:${error.name}`; });
}
</script>"#;

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
fn only_same_origin_frames_use_the_top_documents_relay() {
    glib::MainContext::default().block_on(async {
        let view = fixture_view_with(&enpass_content_manager());
        let (events, _rx) = unbounded();
        let state = connect_enpass(1, &view, &Default::default(), &events, false);
        wait_for_load(&view, || view.load_html(FRAMES, Some("http://localhost/"))).await;
        let run = |code| view.evaluate_javascript(code, None, None, gio::Cancellable::NONE, |_| {});
        let title = || view.title().unwrap_or_default().to_string();

        run("opaque.contentWindow.postMessage(0, '*')");
        poll(|| title() == "opaque:refused", "the opaque frame").await;
        assert!(state.borrow().pending.is_none());

        run("start()");
        poll(|| state.borrow().pending.is_some(), "the frame request").await;
        state.borrow_mut().cancel();
        poll(|| title() == DENIED, "the reply in the frame").await;

        run("start()");
        poll(|| state.borrow().pending.is_some(), "the second request").await;
        run("same.remove()");
        poll(|| state.borrow().pending.is_none(), "the removed frame").await;
    });
}
