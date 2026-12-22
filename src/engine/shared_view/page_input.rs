//! Native clicks and keys for browser-cli, and the wait until the page has handled them.

use std::{cell::RefCell, rc::Rc, time::Duration};

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use glib::object::ObjectExt as _;
use wpe_platform::{DisplayExt as _, Event, EventType, InputSource, Modifiers, ViewExt as _};
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

use super::{WORLD, parse_key_press, run_page_operation};
use crate::engine::{dispatch_input, keycode_for_keyval, script_dialog::Dialogs};
use crate::input::PageInput;

/// A page that is busy for longer gets its reply without a result.
const HANDLED_LIMIT: Duration = Duration::from_secs(1);

/// Resolves after `shared_page.js` saw the release of the pointer, once the
/// handlers and the default action of that event have run.
const POINTER_RELEASED: &str = "await globalThis.__browserPointerReleased; return true;";
const ROUND_TRIP: &str = "return true;";

/// A point in the page view, in its logical pixels.
pub(in crate::engine) struct ClickPoint {
    x: f64,
    y: f64,
}

#[derive(serde::Deserialize)]
struct ClickRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn click_point(rect: ClickRect, zoom: f64) -> Result<ClickPoint, String> {
    if ![rect.x, rect.y, rect.width, rect.height, zoom]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err("click target rectangle is invalid".into());
    }
    if rect.width <= 0.0 || rect.height <= 0.0 || zoom <= 0.0 {
        return Err("Click target is not visible".into());
    }
    Ok(ClickPoint {
        x: (rect.x + rect.width / 2.0) * zoom,
        y: (rect.y + rect.height / 2.0) * zoom,
    })
}

/// Waits until `target` can receive the pointer. `operation` is `click` or `hover`.
pub(in crate::engine) async fn find_click_point(
    view: &WebView,
    allowed: &str,
    operation: &'static str,
    target: &str,
) -> Result<ClickPoint, String> {
    let rect = run_page_operation(view, allowed, operation, target, "").await?;
    let rect =
        serde_json::from_value(rect).map_err(|_| "click target rectangle is invalid".to_owned())?;
    click_point(rect, view.zoom_level())
}

pub(super) fn hover(view: &WebView, point: &ClickPoint) -> Result<wpe_platform::View, String> {
    let surface = view.wpe_view().ok_or("WPE page view is unavailable")?;
    let (x, y) = (point.x, point.y);
    dispatch_input(&surface, PageInput::PointerMove { x, y, modifiers: 0 });
    Ok(surface)
}

pub(in crate::engine) async fn click(
    view: &WebView,
    point: ClickPoint,
    dialogs: Option<&Dialogs>,
) -> Result<(), String> {
    let surface = hover(view, &point)?;
    for (event_type, modifiers, count) in [
        (EventType::PointerDown, Modifiers::POINTER_BUTTON1, 1),
        (EventType::PointerUp, Modifiers::empty(), 0),
    ] {
        let event = Event::pointer_button_new(
            event_type,
            &surface,
            InputSource::Mouse,
            0,
            modifiers,
            1,
            point.x,
            point.y,
            count,
        );
        surface.event(&event);
    }
    wait_until_handled(view, POINTER_RELEASED, dialogs).await;
    Ok(())
}

pub(in crate::engine) async fn press(
    view: &WebView,
    key: &str,
    dialogs: Option<&Dialogs>,
) -> Result<(), String> {
    let surface = view.wpe_view().ok_or("WPE page view is unavailable")?;
    let press = parse_key_press(key).ok_or("unsupported key")?;
    let display = surface.display().ok_or("WPE display is unavailable")?;
    let keycode = display
        .keymap()
        .map(|keymap| keycode_for_keyval(&keymap, press.keyval))
        .unwrap_or_default();
    for event_type in [EventType::KeyboardKeyDown, EventType::KeyboardKeyUp] {
        let event = Event::keyboard_new(
            event_type,
            &surface,
            InputSource::Keyboard,
            0,
            press.modifiers,
            keycode,
            press.keyval,
        );
        surface.event(&event);
    }
    // WebKit sends the release after the page has handled the press.
    wait_until_handled(view, ROUND_TRIP, dialogs).await;
    Ok(())
}

/// Call this directly after the input, before the main loop can run a signal.
///
/// The page's answer to `handled` follows the input. WebKit asks this process
/// before it opens a tab or starts a download, so two more round trips put
/// those requests before the end of the wait. A page that shows a dialog,
/// commits another document or loses its process cannot answer.
async fn wait_until_handled(view: &WebView, handled: &str, dialogs: Option<&Dialogs>) {
    let answers = Box::pin(async {
        for script in [handled, ROUND_TRIP, ROUND_TRIP] {
            let answer =
                view.call_async_javascript_function_future(script, None, Some(WORLD), None);
            if answer.await.is_err() {
                return;
            }
        }
    });
    let (left, page_left) = oneshot::channel::<()>();
    let left = Rc::new(RefCell::new(Some(left)));
    let committed = left.clone();
    let load = view.connect_load_changed(move |_, event| {
        if event == LoadEvent::Committed {
            committed.take();
        }
    });
    let process = view.connect_web_process_terminated(move |_, _| {
        left.take();
    });
    let dialog = dialogs.map(Dialogs::next_shown);
    let interrupted = Box::pin(async {
        match dialog {
            Some(dialog) => match select(page_left, dialog).await {
                Either::Left(_) | Either::Right(_) => {}
            },
            None => drop(page_left.await),
        }
    });
    let limit = glib::timeout_future(HANDLED_LIMIT);
    drop(select(select(answers, interrupted), limit).await);
    view.disconnect(load);
    view.disconnect(process);
}

#[cfg(test)]
mod tests {
    use super::{ClickRect, click_point};

    #[test]
    fn click_uses_css_center_in_wpe_logical_pixels_at_page_zoom() {
        let rect = |width| ClickRect {
            x: 10.0,
            y: 20.0,
            width,
            height: 20.0,
        };
        let point = click_point(rect(40.0), 1.25).unwrap();
        assert_eq!((point.x, point.y), (37.5, 37.5));
        assert!(click_point(rect(0.0), 1.0).is_err());
        assert!(click_point(rect(f64::NAN), 1.0).is_err());
        assert!(click_point(rect(40.0), 0.0).is_err());
    }
}
