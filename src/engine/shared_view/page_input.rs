//! Native clicks and keys for browser-cli, and the wait until the page has handled them.

use std::{cell::Cell, rc::Rc, time::Duration};

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use glib::object::ObjectExt as _;
use pointer_path::{Point, Rect};
use wpe_platform::{DisplayExt as _, Event, EventType, InputSource, Modifiers, ViewExt as _};
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

use super::{WORLD, parse_key_press, run_page_operation};
use crate::engine::{dispatch_input, keycode_for_keyval, script_dialog::Dialogs};
use crate::{input::PageInput, shared_tab::PointerStyle};

mod aim;
use aim::random_seed;
pub(in crate::engine) use aim::{PointerPlace, aim};

/// A page that is busy for longer gets its reply without a result.
const HANDLED_LIMIT: Duration = Duration::from_secs(1);

/// Resolves after `shared_page.js` saw the release of the pointer, once the
/// handlers and the default action of that event have run.
const POINTER_RELEASED: &str = "await globalThis.__browserPointerReleased; return true;";
const ROUND_TRIP: &str = "return true;";
const TAB_CLOSED: &str = "target no longer exists";

/// Waits until `target` can receive the pointer at `place`, a point as fractions of the size of
/// the target. Without `place`, it waits longer, for the center.
async fn find_target(
    view: &WebView,
    allowed: &str,
    operation: &'static str,
    target: &str,
    place: Option<[f64; 2]>,
) -> Result<Rect, String> {
    let place = place.map_or_else(String::new, |place| serde_json::json!(place).to_string());
    let rect = run_page_operation(view, allowed, operation, target, &place).await?;
    let rect =
        serde_json::from_value(rect).map_err(|_| "click target rectangle is invalid".to_owned())?;
    view_rect(rect, view.zoom_level())
}

#[derive(serde::Deserialize)]
struct PageRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Converts CSS pixels to the logical pixels of the view.
fn view_rect(rect: PageRect, zoom: f64) -> Result<Rect, String> {
    if ![rect.x, rect.y, rect.width, rect.height, zoom]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err("click target rectangle is invalid".into());
    }
    if rect.width <= 0.0 || rect.height <= 0.0 || zoom <= 0.0 {
        return Err("Click target is not visible".into());
    }
    Ok(Rect {
        x: rect.x * zoom,
        y: rect.y * zoom,
        width: rect.width * zoom,
        height: rect.height * zoom,
    })
}

fn move_pointer(view: &WebView, point: Point) -> Result<(), String> {
    let surface = view.wpe_view().ok_or("WPE page view is unavailable")?;
    let Point { x, y } = point;
    dispatch_input(&surface, PageInput::PointerMove { x, y, modifiers: 0 });
    Ok(())
}

fn send_button(view: &WebView, event_type: EventType, point: Point) -> Result<(), String> {
    let surface = view.wpe_view().ok_or("WPE page view is unavailable")?;
    let (modifiers, count) = match event_type {
        EventType::PointerDown => (Modifiers::POINTER_BUTTON1, 1),
        _ => (Modifiers::empty(), 0),
    };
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
    Ok(())
}

/// Clicks at the point where `aim` left the pointer. Call it directly after `aim`.
pub(in crate::engine) async fn click(
    view: &glib::WeakRef<WebView>,
    point: Point,
    style: PointerStyle,
    dialogs: Option<&Dialogs>,
) -> Result<(), String> {
    let page = view.upgrade().ok_or(TAB_CLOSED)?;
    send_button(&page, EventType::PointerDown, point)?;
    let mut has_page = true;
    if style == PointerStyle::Hand {
        drop(page);
        let hold = glib::timeout_future(pointer_path::press_duration(random_seed()));
        has_page = while_page_stays(view, dialogs, hold).await.is_ok();
    }
    // The press can close the tab.
    let Some(page) = view.upgrade() else {
        return Ok(());
    };
    // The button must not stay down, also when the press opened a dialog or another page.
    send_button(&page, EventType::PointerUp, point)?;
    if has_page {
        wait_until_handled(&page, POINTER_RELEASED, dialogs).await;
    }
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
    let answers = async {
        for script in [handled, ROUND_TRIP, ROUND_TRIP] {
            let answer =
                view.call_async_javascript_function_future(script, None, Some(WORLD), None);
            if answer.await.is_err() {
                return;
            }
        }
    };
    let view = view.downgrade();
    let answered = Box::pin(while_page_stays(&view, dialogs, answers));
    drop(select(answered, glib::timeout_future(HANDLED_LIMIT)).await);
}

/// Runs `work` until it ends, or until the page shows a dialog, commits another document or
/// loses its process.
pub(super) async fn while_page_stays<T>(
    view: &glib::WeakRef<WebView>,
    dialogs: Option<&Dialogs>,
    work: impl Future<Output = T>,
) -> Result<T, &'static str> {
    let (left, page_left) = oneshot::channel::<&'static str>();
    let _signals = PageSignals::connect(&view.upgrade().ok_or(TAB_CLOSED)?, left);
    let dialog = dialogs.map(Dialogs::next_shown);
    let interrupted = Box::pin(async {
        let Some(dialog) = dialog else {
            return page_left.await.unwrap_or(TAB_CLOSED);
        };
        match select(page_left, dialog).await {
            Either::Left((reason, _)) => reason.unwrap_or(TAB_CLOSED),
            Either::Right(_) => "JavaScript dialog pending",
        }
    });
    match select(interrupted, Box::pin(work)).await {
        Either::Left((reason, _)) => Err(reason),
        Either::Right((result, _)) => Ok(result),
    }
}

struct PageSignals {
    view: glib::WeakRef<WebView>,
    handlers: Vec<glib::SignalHandlerId>,
}

impl PageSignals {
    fn connect(view: &WebView, left: oneshot::Sender<&'static str>) -> Self {
        let left = Rc::new(Cell::new(Some(left)));
        let report = move |reason| {
            if let Some(left) = left.take() {
                // The wait can have ended.
                let _ = left.send(reason);
            }
        };
        let committed = report.clone();
        let load = view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Committed {
                committed("document changed");
            }
        });
        let process = view.connect_web_process_terminated(move |_, _| report("page crashed"));
        Self {
            view: view.downgrade(),
            handlers: vec![load, process],
        }
    }
}

impl Drop for PageSignals {
    fn drop(&mut self) {
        if let Some(view) = self.view.upgrade() {
            self.handlers.drain(..).for_each(|id| view.disconnect(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PageRect, Rect, view_rect};

    #[test]
    fn a_target_uses_wpe_logical_pixels_at_page_zoom() {
        let rect = |width| PageRect {
            x: 10.0,
            y: 20.0,
            width,
            height: 20.0,
        };
        let expected = Rect {
            x: 12.5,
            y: 25.0,
            width: 50.0,
            height: 25.0,
        };
        assert_eq!(view_rect(rect(40.0), 1.25).unwrap(), expected);
        assert!(view_rect(rect(0.0), 1.0).is_err());
        assert!(view_rect(rect(f64::NAN), 1.0).is_err());
        assert!(view_rect(rect(40.0), 0.0).is_err());
    }
}
