//! Passkey replies through the real WebKit bridge, before and after WebKit
//! releases its idle UI-process deserialization context (10 s), and requests from frames.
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

const LOGIN_FRAME: &str = r#"<!doctype html><style>body{margin:0}</style>
<iframe id=same style="position:absolute;left:100px;top:150px;width:400px;height:200px;border:2px solid;padding:10px"
  srcdoc="<style>body{margin:0}input{box-sizing:border-box;width:260px;height:40px;border:0;padding:0}</style>
  <input type=password autofocus>"></iframe>"#;

fn click(view: &WebView, x: f64, y: f64) {
    for pressed in [true, false] {
        dispatch_input(
            &view.wpe_view().unwrap(),
            PageInput::PointerButton {
                pressed,
                button: 1,
                x,
                y,
                count: 1,
                modifiers: 0,
            },
        );
    }
}

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
fn a_login_field_in_a_same_origin_frame_is_filled_until_the_frame_goes_away() {
    glib::MainContext::default().block_on(async {
        let view = fixture_view_with(&enpass_content_manager());
        let (events, mut rx) = unbounded();
        let state = connect_enpass(1, &view, &Default::default(), &events, false);
        wait_for_load(&view, || {
            view.load_html(LOGIN_FRAME, Some("http://localhost/"))
        })
        .await;
        let binding = state.borrow().login_binding(&view).unwrap();
        view.evaluate_javascript_future(
            "same.contentDocument.querySelector('input').focus()",
            None,
            None,
        )
        .await
        .unwrap();

        // The field starts at (112, 162): frame position, border and padding.
        click(&view, 112. + 240., 162. + 20.);
        let mut opened = None;
        poll(
            || {
                while let Ok(event) = rx.try_recv() {
                    if let Event::OpenInlineLogins {
                        target,
                        field_bounds,
                        ..
                    } = event
                    {
                        opened = Some((target, field_bounds));
                    }
                }
                opened.is_some()
            },
            "the picker request",
        )
        .await;
        let (target, bounds) = opened.unwrap();
        assert_eq!(target.document, binding.document);
        assert_eq!(bounds.origin, point(px(112.), px(162.)));
        assert_eq!(bounds.bottom_right(), point(px(372.), px(202.)));

        let fill = || {
            let login: enpass::SecretString =
                serde_json::from_value(r#"["alex","fixture-secret"]"#.into()).unwrap();
            evaluate_login_fill(
                &view,
                &binding.origin,
                &binding.document,
                login,
                FillTarget::Inline,
            )
        };
        assert!(matches!(fill().await, LoginFillOutcome::Filled));
        let value = view
            .evaluate_javascript_future(
                "same.contentDocument.querySelector('input').value",
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(value.to_str(), "fixture-secret");

        state.borrow_mut().logins = Some(LoginOperation {
            query: 1,
            binding: binding.clone(),
            inline: Some(target),
            choices: None,
            task: glib::MainContext::default().spawn_local(std::future::pending()),
        });
        view.evaluate_javascript(
            "same.srcdoc = '<input type=password>'",
            None,
            None,
            gio::Cancellable::NONE,
            |_| {},
        );
        poll(|| state.borrow().logins.is_none(), "the navigated frame").await;
        let mut closed = false;
        while let Ok(event) = rx.try_recv() {
            closed |= matches!(event, Event::LoginEligibility { eligible: true, .. });
        }
        assert!(closed, "the open picker was not told to close");
        assert!(matches!(fill().await, LoginFillOutcome::NoField));
    });
}
