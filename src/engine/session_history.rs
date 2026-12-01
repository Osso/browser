use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::channel::mpsc::UnboundedSender;
use glib::object::ObjectExt as _;
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _, WebViewSessionState};

use super::{Event, TabId, send_event};

pub(super) fn connect_history_signals(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) {
    if let Some(list) = view.back_forward_list() {
        let view = view.downgrade();
        let events = events.clone();
        list.connect_local("changed", true, move |_| {
            if let Some(view) = view.upgrade() {
                send_history(tab, &view, &events);
            }
            None
        });
    }
    let events = events.clone();
    view.connect_load_changed(move |view, event| {
        if matches!(event, LoadEvent::Committed | LoadEvent::Finished) {
            send_history(tab, view, &events);
        }
    });
}

fn send_history(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) {
    let current = view
        .back_forward_list()
        .and_then(|list| list.current_item());
    let Some(url) = current.and_then(|item| item.uri()) else {
        return;
    };
    let Some(bytes) = view.session_state().and_then(|state| state.serialize()) else {
        return;
    };
    send_event(
        events,
        Event::SessionHistory {
            tab,
            url: url.into(),
            history: STANDARD.encode(bytes),
        },
    );
}

pub(super) fn decode_history(tab: TabId, history: Option<String>) -> Option<WebViewSessionState> {
    let encoded = history?;
    match STANDARD.decode(encoded) {
        Ok(bytes) => Some(WebViewSessionState::new(&glib::Bytes::from_owned(bytes))),
        Err(error) => {
            log::warn!("tab {tab}: decode saved WebKit history: {error}");
            None
        }
    }
}
