//! Finds text in a page with WebKit's find controller, which also marks the matches.

use futures::channel::mpsc::UnboundedSender;
use wpe_webkit::{FindOptions, WebView, WebViewExt as _};

use super::{Event, TabId, send_event};

/// WebKit reports a page with more matches as [`u32::MAX`].
pub const MAX_COUNTED: u32 = 1000;

#[derive(Debug)]
pub enum Find {
    Text(String),
    Next,
    Previous,
    /// Removes the marks.
    Finish,
}

pub(super) fn connect(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) {
    let Some(controller) = view.find_controller() else {
        return;
    };
    let tx = events.clone();
    controller.connect_found_text(move |_, matches| {
        send_event(&tx, Event::Found { tab, matches });
    });
    let tx = events.clone();
    controller.connect_failed_to_find_text(move |_| {
        send_event(&tx, Event::Found { tab, matches: 0 });
    });
}

pub(super) fn run(view: &WebView, find: &Find) {
    let Some(controller) = view.find_controller() else {
        return;
    };
    let options = FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND;
    match find {
        Find::Text(text) => controller.search(text, options.bits(), MAX_COUNTED),
        Find::Next => controller.search_next(),
        Find::Previous => controller.search_previous(),
        Find::Finish => controller.search_finish(),
    }
}
