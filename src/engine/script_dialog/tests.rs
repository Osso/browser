use super::*;
use crate::{
    engine::page_context_menu::tests::{fixture_view, wait_for_load},
    shared_tab::DialogAction,
};
use futures::{
    StreamExt as _,
    channel::mpsc::{UnboundedReceiver, unbounded},
    future::{Either, select},
};
use serde_json::{Value, json};
use std::time::Duration;

const TAB: TabId = 42;
const URL: &str = "https://example.test:8443/page?q=private#fragment";
const ORIGIN: &str = "https://example.test:8443";

async fn next_request(events: &mut UnboundedReceiver<Event>) -> Request {
    let Some(Event::ScriptDialog {
        tab: TAB,
        request: Some(request),
    }) = events.next().await
    else {
        panic!("expected a script dialog on the owning tab");
    };
    assert_eq!(request.origin, ORIGIN);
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

fn inspect_agent_dialog(dialogs: &Dialogs) -> Value {
    let response = dialogs.agent_dialog(DialogAction::Inspect).unwrap();
    serde_json::from_str(&response).expect("Agent dialog inspection returned invalid JSON")
}

async fn next_agent_dialog(dialogs: &Dialogs, kind: &str, text: &str) -> String {
    loop {
        let pending = inspect_agent_dialog(dialogs);
        if pending.is_null() {
            glib::timeout_future(Duration::from_millis(10)).await;
            continue;
        }
        let id = pending["id"].as_str().expect("expected a string dialog id");
        assert_eq!(
            pending,
            json!({"id": id, "type": kind, "text": text, "origin": ORIGIN})
        );
        return id.to_owned();
    }
}

async fn reply_to_agent_confirms(dialogs: &Dialogs, stale_id: String) {
    let id = next_agent_dialog(dialogs, "confirm", "Proceed?").await;
    assert!(
        dialogs
            .agent_dialog(DialogAction::Accept { id: stale_id })
            .is_err(),
        "a closed dialog id must not accept the next confirm"
    );
    assert!(
        dialogs
            .agent_dialog(DialogAction::Answer {
                id: id.clone(),
                text: "not a prompt".into(),
            })
            .is_err(),
        "a text answer must not resolve a confirm"
    );
    dialogs.agent_dialog(DialogAction::Accept { id }).unwrap();
    let id = next_agent_dialog(dialogs, "confirm", "Reject?").await;
    dialogs.agent_dialog(DialogAction::Dismiss { id }).unwrap();
}

async fn reply_to_agent_prompts(dialogs: &Dialogs) {
    let id = next_agent_dialog(dialogs, "prompt", "Default?").await;
    dialogs.agent_dialog(DialogAction::Accept { id }).unwrap();
    let id = next_agent_dialog(dialogs, "prompt", "No default?").await;
    dialogs.agent_dialog(DialogAction::Accept { id }).unwrap();
    for (message, text) in [("Edit?", " edited ✓ "), ("Empty?", "")] {
        let id = next_agent_dialog(dialogs, "prompt", message).await;
        dialogs
            .agent_dialog(DialogAction::Answer {
                id,
                text: text.into(),
            })
            .unwrap();
    }
    let id = next_agent_dialog(dialogs, "prompt", "Dismiss?").await;
    dialogs.agent_dialog(DialogAction::Dismiss { id }).unwrap();
}

async fn exercise_agent_dialogs() {
    let (tx, mut events) = unbounded();
    let web = fixture_view();
    let dialogs = Dialogs::connect(TAB, &web, &tx, true, false)
        .expect("Agent dialogs must be available in both builds");
    wait_for_load(&web, || web.load_html("<p>Agent</p>", Some(URL))).await;
    assert_eq!(inspect_agent_dialog(&dialogs), Value::Null);

    let script = r#"[alert('<b>Notice</b>'), confirm('Proceed?'), confirm('Reject?'),
        prompt('Default?', 'seed'), prompt('No default?'), prompt('Edit?', 'seed'),
        prompt('Empty?', 'seed'), prompt('Dismiss?', 'seed'), prompt('Retire?', 'seed'), confirm('Old document?')]"#;
    let respond = async {
        let id = next_agent_dialog(&dialogs, "alert", "<b>Notice</b>").await;
        dialogs
            .agent_dialog(DialogAction::Accept { id: id.clone() })
            .unwrap();
        reply_to_agent_confirms(&dialogs, id).await;
        reply_to_agent_prompts(&dialogs).await;
        let id = next_agent_dialog(&dialogs, "prompt", "Retire?").await;
        dialogs.invalidate();
        assert!(
            dialogs.agent_dialog(DialogAction::Dismiss { id }).is_err(),
            "cancellation must retire the dialog id"
        );
    };
    let (result, ()) = futures::join!(evaluate(&web, script), respond);
    assert_eq!(
        result,
        r#"[null,true,false,"seed",""," edited ✓ ","",null,null,false]"#
    );
    assert_eq!(inspect_agent_dialog(&dialogs), Value::Null);
    assert!(
        events.try_recv().is_err(),
        "Agent dialogs emitted a GPUI event"
    );
}

async fn exercise_dialogs() {
    exercise_agent_dialogs().await;
    let (tx, mut events) = unbounded();
    let web = fixture_view();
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
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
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

#[test]
fn a_dialog_ends_the_command_that_its_page_holds() {
    let (events, _received) = unbounded();
    let dialogs = Dialogs {
        tab: TAB,
        agent: true,
        events,
        origin: RefCell::default(),
        pending: RefCell::default(),
        waiting: RefCell::default(),
    };
    let held = std::future::pending::<Result<(), String>>();
    let command = shared_view::unless_dialog(Some(&dialogs), held);
    let mut command = std::pin::pin!(command);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(command.as_mut().poll(&mut context).is_pending());
    dialogs.announce();
    let std::task::Poll::Ready(result) = command.poll(&mut context) else {
        panic!("the command still waits behind the dialog");
    };
    assert!(result.unwrap_err().contains("opened a JavaScript dialog"));
}
