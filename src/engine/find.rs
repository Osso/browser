//! Finds text in a page with WebKit's find controller, which also marks the matches.

use futures::channel::mpsc::UnboundedSender;
use wpe_webkit::{FindOptions, WebView, WebViewExt as _};

use super::{Event, TabId, send_event};

const WORLD: &str = "browser-find";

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
        Find::Text(text) => {
            collapse_selection(view);
            controller.search(text, options.bits(), MAX_COUNTED);
        }
        Find::Next => controller.search_next(),
        Find::Previous => controller.search_previous(),
        Find::Finish => controller.search_finish(),
    }
}

/// WebKit searches after the selection, which is the match of the text typed so far. From the
/// start of that match, a longer text can match at the same place.
fn collapse_selection(view: &WebView) {
    view.evaluate_javascript(
        "if (getSelection().rangeCount) getSelection().collapseToStart()",
        Some(WORLD),
        None,
        gio::Cancellable::NONE,
        |result| {
            if let Err(error) = result {
                log::warn!("find in page: move the selection: {error}");
            }
        },
    );
}
