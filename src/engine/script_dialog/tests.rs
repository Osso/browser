use super::*;
use crate::engine::page_context_menu::tests::{fixture_view, wait_for_load};
use futures::{
    StreamExt as _,
    channel::mpsc::{UnboundedReceiver, unbounded},
    future::{Either, select},
};
use std::time::Duration;

const TAB: TabId = 42;
const URL: &str = "https://example.test:8443/page?q=private#fragment";

async fn next_request(events: &mut UnboundedReceiver<Event>) -> Request {
    let Some(Event::ScriptDialog {
        tab: TAB,
        request: Some(request),
    }) = events.next().await
    else {
        panic!("expected a script dialog on the owning tab");
    };
    assert_eq!(request.origin, "https://example.test:8443");
    request
}

async fn evaluate(web: &WebView, source: &str) -> String {
    web.evaluate_javascript_future(source, None, None)
        .await
        .unwrap()
        .to_json(0)
        .unwrap()
        .into()
}

async fn answer_sequence(web: &WebView, events: &mut UnboundedReceiver<Event>) {
    let script = r#"[alert('<b>Notice</b>'), confirm('Proceed?'), prompt('Value?', 'seed'),
        prompt('Empty?', 'default'), confirm('Reject?'), prompt('Cancel?', 'default')]"#;
    let respond = async {
        let alert = next_request(events).await;
        assert_eq!(alert.kind, Kind::Alert);
        assert_eq!(alert.message, "<b>Notice</b>");
        alert.reply.send(String::new()).unwrap();
        let confirm = next_request(events).await;
        assert_eq!(confirm.kind, Kind::Confirm);
        confirm.reply.send(String::new()).unwrap();
        let prompt = next_request(events).await;
        assert_eq!(prompt.kind, Kind::Prompt("seed".into()));
        assert_eq!(prompt.message, "Value?");
        prompt.reply.send(" edited ✓ ".into()).unwrap();
        next_request(events)
            .await
            .reply
            .send(String::new())
            .unwrap();
        drop(next_request(events).await);
        drop(next_request(events).await);
    };
    let (result, ()) = futures::join!(evaluate(web, script), respond);
    assert_eq!(result, r#"[null,true," edited ✓ ","",false,null]"#);
}

async fn hide_during_confirm(web: &WebView, events: &mut UnboundedReceiver<Event>) {
    let hide = async {
        // The UI queued OK, but the tab was hidden before the engine handled it.
        next_request(events)
            .await
            .reply
            .send(String::new())
            .unwrap();
        web.wpe_view().unwrap().unmap();
        assert!(matches!(
            events.next().await,
            Some(Event::ScriptDialog {
                tab: TAB,
                request: None
            })
        ));
    };
    let (result, ()) = futures::join!(evaluate(web, "[confirm('Hide?'), prompt('Hidden?')]"), hide);
    assert_eq!(result, "[false,null]");
}

async fn exercise_dialogs() {
    let (tx, mut events) = unbounded();
    let web = fixture_view();
    assert!(Dialogs::connect(TAB, &web, &tx, true, false).is_none());
    assert!(Dialogs::connect(TAB, &web, &tx, false, true).is_none());
    wait_for_load(&web, || web.load_html("<p>excluded</p>", Some(URL))).await;
    let denied = "[confirm('No'), prompt('No')]";
    assert_eq!(evaluate(&web, denied).await, "[false,null]");
    let Some(_dialogs) = Dialogs::connect(TAB, &web, &tx, false, false) else {
        assert_ne!(crate::APP_ID, "browser");
        return;
    };
    wait_for_load(&web, || web.load_html("<p>ordinary</p>", Some(URL))).await;
    web.wpe_view().unwrap().focus_out();
    answer_sequence(&web, &mut events).await;
    hide_during_confirm(&web, &mut events).await;
    web.wpe_view().unwrap().map();
    wait_for_load(&web, || web.load_html("<p>opaque</p>", None)).await;
    assert_eq!(evaluate(&web, denied).await, "[false,null]");
}

#[test]
#[ignore = "requires WPE headless graphics"]
fn script_dialogs_require_explicit_replies_on_visible_user_tabs() {
    glib::MainContext::default().block_on(async {
        let timeout = glib::timeout_future(Duration::from_secs(10));
        assert!(
            matches!(
                select(Box::pin(exercise_dialogs()), timeout).await,
                Either::Left(_)
            ),
            "script dialog stalled"
        );
    });
}
