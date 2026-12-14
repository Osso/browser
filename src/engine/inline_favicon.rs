use super::{Event, TabId, encode_rgba_png, send_event, send_favicon};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::channel::mpsc::UnboundedSender;
use glib::object::ObjectExt as _;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

const WORLD: &str = "browser-inline-favicon";

pub(super) fn connect(
    tab: TabId,
    view: &WebView,
    events: &UnboundedSender<Event>,
    active: Rc<Cell<bool>>,
) {
    let manager = view
        .user_content_manager()
        .expect("WebView content manager");
    // Related views can share a content controller. Address each view separately.
    let handler = format!("favicon{tab}");
    let weak = view.downgrade();
    let tx = events.clone();
    manager.connect_script_message_received(Some(&handler), move |_, value| {
        let Some(view) = weak.upgrade() else { return };
        let Some(json) = value.to_json(0) else { return };
        let Ok((uri, pixels)) = serde_json::from_str::<(String, Option<String>)>(&json) else {
            return;
        };
        if view.uri().as_deref() != Some(uri.as_str()) {
            return;
        }
        let Some(pixels) = pixels else {
            active.set(false);
            return send_favicon(tab, &view, &tx);
        };
        let png = match inline_png(&pixels) {
            Ok(png) => png,
            Err(error) => return log::warn!("tab {tab} inline favicon: {error}"),
        };
        active.set(true);
        send_event(
            &tx,
            Event::Favicon {
                tab,
                uri: Some(uri),
                png: Some(Arc::new(png)),
            },
        );
    });
    if !manager.register_script_message_handler(&handler, Some(WORLD)) {
        log::error!("could not register inline favicon handler for tab {tab}");
        return;
    }
    observe_document(tab, view, handler);
}

fn observe_document(tab: TabId, view: &WebView, handler: String) {
    view.connect_load_changed(move |view, event| {
        if event != LoadEvent::Finished {
            return;
        }
        let args = glib::VariantDict::new(None);
        args.insert("handler", handler.as_str());
        view.call_async_javascript_function(
            include_str!("../../assets/inline-favicon.js"),
            Some(&args.end()),
            Some(WORLD),
            None,
            gio::Cancellable::NONE,
            move |result| {
                if let Err(error) = result {
                    log::debug!("inline favicon observer for tab {tab}: {error}");
                }
            },
        );
    });
}

fn inline_png(encoded: &str) -> Result<Vec<u8>, String> {
    let mut pixels = [0; 32 * 32 * 4];
    if STANDARD.decode_slice(encoded, &mut pixels).ok() != Some(pixels.len()) {
        return Err("expected 32 × 32 RGBA pixels".into());
    }
    encode_rgba_png(32, 32, &pixels)
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    use super::inline_png;

    #[test]
    fn inline_favicons_need_exactly_32_by_32_rgba_pixels() {
        let pixels = vec![200; 32 * 32 * 4];
        let png = inline_png(&STANDARD.encode(&pixels)).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert_eq!((reader.info().width, reader.info().height), (32, 32));

        let expected = Err("expected 32 × 32 RGBA pixels".to_owned());
        for len in [pixels.len() - 4, pixels.len() + 4] {
            assert_eq!(inline_png(&STANDARD.encode(vec![200; len])), expected);
        }
        assert_eq!(inline_png("not base64!"), expected);
    }
}
