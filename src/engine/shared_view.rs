//! Page-only commands for opted-in, non-private shared tabs.

use std::sync::mpsc::SyncSender;

use base64::Engine as _;
use url::Url;
use wpe_platform::{DisplayExt as _, Event, EventType, InputSource, Modifiers, ViewExt as _};
use wpe_webkit::{SnapshotOptions, SnapshotRegion, WebView, WebViewExt as _};

use crate::shared_tab::SharedCommand;

mod pixels;

pub(super) mod upload;

const WORLD: &str = "browser-shared-view";
const EVAL_WORLD: &str = "browser-cli-eval";

// Command values stay data in the isolated world. This code never builds JS
// source from a selector, key, or value.
const PAGE_OPERATION: &str = include_str!("../../assets/shared_page.js");

pub(super) fn poll_document(
    entry: &super::EngineTab,
    command: SharedCommand,
    reply: SyncSender<Result<String, String>>,
) {
    let committed = entry.passkeys.borrow().document_id.is_some();
    let current = entry.web_view.uri().as_deref().and_then(origin);
    if committed && let Some(allowed) = current {
        execute_script(&entry.web_view, &allowed, command, reply);
        return;
    }
    let empty = if matches!(command, SharedCommand::Count(_)) {
        "0"
    } else {
        "false"
    };
    answer(&reply, Ok(empty.into()));
}

/// Element controls live in the isolated `WORLD`, invisible to the page, so
/// every tab gets them: a user can share any tab with browser-cli.
pub(super) fn install_controls(view: &WebView) {
    use wpe_webkit::{UserContentInjectedFrames, UserScript, UserScriptInjectionTime};
    if let Some(manager) = view.user_content_manager() {
        manager.add_script(&UserScript::for_world(
            include_str!("../../assets/shared_controls.js"),
            UserContentInjectedFrames::TopFrame,
            UserScriptInjectionTime::Start,
            WORLD,
            &[],
            &[],
        ));
    }
}

/// Console and exception capture wraps main-world globals the page can see,
/// so only browser-cli tabs get it.
pub(super) fn install_runtime(view: &WebView) {
    use wpe_webkit::{UserContentInjectedFrames, UserScript, UserScriptInjectionTime};
    if let Some(manager) = view.user_content_manager() {
        manager.add_script(&UserScript::new(
            include_str!("../../assets/runtime_capture.js"),
            UserContentInjectedFrames::TopFrame,
            UserScriptInjectionTime::Start,
            &[],
            &[],
        ));
    }
}

fn read_runtime(view: &WebView, source: &str, reply: SyncSender<Result<String, String>>) {
    let pending = view.evaluate_javascript_future(source, None, None);
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let rows = pending
            .await
            .ok()
            .and_then(|value| value.to_json(0))
            .filter(|text| text.starts_with('['))
            .map(|text| text.to_string())
            .ok_or_else(|| "unavailable".to_string());
        answer(&reply, rows);
    });
}

/// Execute one page-scoped operation against the supplied WebView only.
pub(super) fn execute(
    web_view: &WebView,
    allowed: &str,
    command: SharedCommand,
    reply: SyncSender<Result<String, String>>,
) {
    let committed = match committed_origin(web_view) {
        Ok(origin) if origin == allowed => origin,
        Ok(_) => {
            return answer(
                &reply,
                Err("current page origin does not match the allowed origin".into()),
            );
        }
        Err(error) => return answer(&reply, Err(error)),
    };

    match command {
        SharedCommand::List => answer(
            &reply,
            Err("tab discovery belongs to the browser window model".into()),
        ),
        SharedCommand::Open(_) | SharedCommand::New(_) => answer(
            &reply,
            Err("navigation belongs to the browser window model".into()),
        ),
        SharedCommand::Attach(files) => upload::execute(web_view, &committed, files, reply),
        SharedCommand::RuntimeConsole => {
            read_runtime(web_view, "globalThis.__browserRuntime('console')", reply)
        }
        SharedCommand::RuntimeExceptions => {
            read_runtime(web_view, "globalThis.__browserRuntime('exceptions')", reply)
        }
        SharedCommand::Press(key) => send_key(web_view, &key, &reply),
        SharedCommand::Screenshot => capture_viewport(web_view, reply),
        SharedCommand::ScreenshotFull => capture_document(web_view, &committed, reply),
        SharedCommand::ScreenshotElement(target) => {
            capture_controls(web_view, &committed, Some(target), reply)
        }
        SharedCommand::ScreenshotAnnotated => capture_controls(web_view, &committed, None, reply),
        SharedCommand::EnpassFill { .. } => answer(&reply, Err("unavailable".into())),
        command => execute_script(web_view, &committed, command, reply),
    }
}

fn execute_script(
    web_view: &WebView,
    committed: &str,
    command: SharedCommand,
    reply: SyncSender<Result<String, String>>,
) {
    let (operation, target, value) = match command {
        SharedCommand::Url => ("url", String::new(), String::new()),
        SharedCommand::Title => ("title", String::new(), String::new()),
        SharedCommand::Text(selector) => ("text", selector, String::new()),
        SharedCommand::Eval(script) => ("eval", script, String::new()),
        SharedCommand::Snapshot(scope, diff) => ("snapshot", scope, diff.to_string()),
        SharedCommand::Count(selector) => ("count", selector, String::new()),
        SharedCommand::FieldValue(selector) => ("value", selector, String::new()),
        SharedCommand::Attr(selector, name) => ("attr", selector, name),
        SharedCommand::Html(selector) => ("html", selector, String::new()),
        SharedCommand::WaitState(target, kind) => ("wait_state", target, kind),
        SharedCommand::Click(selector) => ("click", selector, String::new()),
        SharedCommand::Hover(selector) => ("hover", selector, String::new()),
        SharedCommand::Check(selector, checked) => ("check", selector, checked.to_string()),
        SharedCommand::Select(selector, value) => ("select", selector, value),
        SharedCommand::Scroll(selector, x, y) => {
            ("scroll", selector, serde_json::json!([x, y]).to_string())
        }
        SharedCommand::Fill(selector, value) => ("fill", selector, value),
        SharedCommand::Type(selector, value) => ("type", selector, value),
        _ => return answer(&reply, Err("unsupported page operation".into())),
    };

    let args = glib::VariantDict::new(None);
    args.insert("allowed", committed);
    args.insert("operation", operation);
    args.insert("target", target.as_str());
    args.insert("value", value.as_str());
    // Keep user scripts separate from the globals used by fixed page operations.
    let world = if operation == "eval" {
        EVAL_WORLD
    } else {
        WORLD
    };
    let pending = web_view.call_async_javascript_function_future(
        PAGE_OPERATION,
        Some(&args.end()),
        Some(world),
        None,
    );
    let view = web_view.wpe_view();
    let zoom = web_view.zoom_level();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = pending
            .await
            .map_err(|error| page_operation_error(operation, &error))
            .and_then(|value| {
                value
                    .to_json(0)
                    .ok_or_else(|| "shared page returned no result".to_owned())
            })
            .and_then(|json| {
                serde_json::from_str::<serde_json::Value>(json.as_str())
                    .map_err(|_| "shared page returned an invalid result".to_owned())
            })
            .and_then(|value| page_result(operation, value, view.as_ref(), zoom));
        answer(&reply, result);
    });
}

/// Keep the operation in the message and retain the WebKit/glib cause so a
/// page-script exception is not reduced to `script` or `invalid argument`.
fn page_operation_error(operation: &str, error: &glib::Error) -> String {
    format!("shared page operation failed: {operation}: {error}")
}

fn page_result(
    operation: &str,
    value: serde_json::Value,
    view: Option<&wpe_platform::View>,
    zoom: f64,
) -> Result<String, String> {
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(error.to_owned());
    }
    match operation {
        "click" | "hover" => {
            let view = view.ok_or_else(|| "WPE page view is unavailable".to_owned())?;
            let rect: ClickRect = serde_json::from_value(value)
                .map_err(|_| "click target rectangle is invalid".to_owned())?;
            let (x, y) = click_point(rect, zoom)?;
            super::dispatch_input(
                view,
                crate::input::PageInput::PointerMove { x, y, modifiers: 0 },
            );
            if operation == "hover" {
                Ok("ok".into())
            } else {
                dispatch_click(view, x, y);
                Ok("✓ Clicked".into())
            }
        }
        "fill" => Ok("✓ Filled".into()),
        "type" => Ok("✓ Typed".into()),
        _ => value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "shared page returned a non-string result".to_owned()),
    }
}

#[derive(serde::Deserialize)]
struct ClickRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn click_point(rect: ClickRect, zoom: f64) -> Result<(f64, f64), String> {
    if ![rect.x, rect.y, rect.width, rect.height, zoom]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err("click target rectangle is invalid".into());
    }
    if rect.width <= 0.0 || rect.height <= 0.0 || zoom <= 0.0 {
        return Err("Click target is not visible".into());
    }
    Ok((
        (rect.x + rect.width / 2.0) * zoom,
        (rect.y + rect.height / 2.0) * zoom,
    ))
}

fn dispatch_click(view: &wpe_platform::View, x: f64, y: f64) {
    use wpe_platform::ViewExt as _;
    for (event_type, modifiers, count) in [
        (EventType::PointerDown, Modifiers::POINTER_BUTTON1, 1),
        (EventType::PointerUp, Modifiers::empty(), 0),
    ] {
        let event = Event::pointer_button_new(
            event_type,
            view,
            InputSource::Mouse,
            0,
            modifiers,
            1,
            x,
            y,
            count,
        );
        view.event(&event);
    }
}

fn send_key(web_view: &WebView, key: &str, reply: &SyncSender<Result<String, String>>) {
    let Some(view) = web_view.wpe_view() else {
        return answer(reply, Err("WPE page view is unavailable".into()));
    };
    let Some(KeyPress { modifiers, keyval }) = parse_key_press(key) else {
        return answer(reply, Err("unsupported key".into()));
    };
    let display = match view.display() {
        Some(display) => display,
        None => return answer(reply, Err("WPE display is unavailable".into())),
    };
    let keycode = display
        .keymap()
        .map(|keymap| super::keycode_for_keyval(&keymap, keyval))
        .unwrap_or_default();
    for event_type in [EventType::KeyboardKeyDown, EventType::KeyboardKeyUp] {
        let event = Event::keyboard_new(
            event_type,
            &view,
            InputSource::Keyboard,
            0,
            modifiers,
            keycode,
            keyval,
        );
        view.event(&event);
    }
    answer(reply, Ok("✓ Pressed".into()));
}

#[derive(Debug, PartialEq)]
struct KeyPress {
    modifiers: Modifiers,
    keyval: u32,
}

/// Parses one key, or `Modifier+...+Key`. Clipboard keys have no result.
fn parse_key_press(text: &str) -> Option<KeyPress> {
    if let Some(keyval) = keyval(text) {
        return Some(KeyPress {
            modifiers: Modifiers::empty(),
            keyval,
        });
    }
    let (names, key) = match text.strip_suffix("++") {
        Some(names) => (names, "+"),
        None => text.rsplit_once('+')?,
    };
    let modifiers = names
        .split('+')
        .map(key_modifier)
        .try_fold(Modifiers::empty(), |all, one| Some(all | one?))?;
    let key = if modifiers.contains(Modifiers::KEYBOARD_SHIFT) {
        shifted_letter(key)
    } else {
        key.to_owned()
    };
    let press = KeyPress {
        modifiers,
        keyval: keyval(&key)?,
    };
    (!uses_clipboard(&press)).then_some(press)
}

fn key_modifier(name: &str) -> Option<Modifiers> {
    match name.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => Some(Modifiers::KEYBOARD_CONTROL),
        "shift" => Some(Modifiers::KEYBOARD_SHIFT),
        "alt" => Some(Modifiers::KEYBOARD_ALT),
        "meta" | "super" => Some(Modifiers::KEYBOARD_META),
        _ => None,
    }
}

fn shifted_letter(key: &str) -> String {
    if key.chars().count() == 1 {
        key.to_uppercase()
    } else {
        key.to_owned()
    }
}

/// All tabs share the engine's clipboard, so a paste here could read text that
/// the user copied in another tab.
fn uses_clipboard(press: &KeyPress) -> bool {
    const INSERT: u32 = 0xff63;
    const DELETE: u32 = 0xffff;
    let control = press.modifiers.contains(Modifiers::KEYBOARD_CONTROL);
    let shift = press.modifiers.contains(Modifiers::KEYBOARD_SHIFT);
    let letter = char::from_u32(press.keyval).map(|key| key.to_ascii_lowercase());
    (control && matches!(letter, Some('c' | 'x' | 'v')))
        || ((control || shift) && press.keyval == INSERT)
        || (shift && press.keyval == DELETE)
}

fn keyval(key: &str) -> Option<u32> {
    named_keyval(key).or_else(|| character_keyval(key))
}

fn named_keyval(key: &str) -> Option<u32> {
    const NAMED_KEYS: &[(&str, u32)] = &[
        ("enter", 0xff0d),
        ("return", 0xff0d),
        ("backspace", 0xff08),
        ("tab", 0xff09),
        ("escape", 0xff1b),
        ("esc", 0xff1b),
        ("delete", 0xffff),
        ("insert", 0xff63),
        ("home", 0xff50),
        ("arrowleft", 0xff51),
        ("left", 0xff51),
        ("arrowup", 0xff52),
        ("up", 0xff52),
        ("arrowright", 0xff53),
        ("right", 0xff53),
        ("arrowdown", 0xff54),
        ("down", 0xff54),
        ("pageup", 0xff55),
        ("pagedown", 0xff56),
        ("end", 0xff57),
        ("space", 0x20),
        ("shift", 0xffe1),
        ("control", 0xffe3),
        ("ctrl", 0xffe3),
        ("alt", 0xffe9),
        ("meta", 0xffeb),
        ("super", 0xffeb),
    ];
    let name = key.to_ascii_lowercase();
    NAMED_KEYS
        .iter()
        .find_map(|(candidate, keyval)| (*candidate == name).then_some(*keyval))
        .or_else(|| function_keyval(&name))
}

fn function_keyval(name: &str) -> Option<u32> {
    let number = name.strip_prefix('f')?.parse::<u32>().ok()?;
    (1..=35).contains(&number).then_some(0xffbe + number - 1)
}

fn character_keyval(key: &str) -> Option<u32> {
    let mut chars = key.chars();
    let character = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let code = character as u32;
    Some(
        if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
            code
        } else {
            0x0100_0000 + code
        },
    )
}

fn answer(reply: &SyncSender<Result<String, String>>, result: Result<String, String>) {
    let _ = reply.send(result);
}

fn committed_origin(web_view: &WebView) -> Result<String, String> {
    if web_view.is_loading() {
        return Err("page is loading; committed origin is not available".into());
    }
    let uri = web_view
        .uri()
        .ok_or_else(|| "page has no committed URI".to_owned())?;
    origin(&uri).ok_or_else(|| "page must use HTTP or HTTPS".into())
}

pub(super) fn origin(uri: &str) -> Option<String> {
    let url = Url::parse(uri).ok()?;
    match (url.scheme(), url.host_str()?) {
        ("https" | "http", _) => Some(url.origin().ascii_serialization()),
        _ => None,
    }
}

fn capture_controls(
    view: &WebView,
    origin: &str,
    target: Option<String>,
    reply: SyncSender<Result<String, String>>,
) {
    let args = glib::VariantDict::new(None);
    args.insert("allowed", origin);
    args.insert("selector", target.as_deref().unwrap_or_default());
    args.insert("annotated", if target.is_none() { "yes" } else { "no" });
    let query = view.call_async_javascript_function_future(
        "if (self.origin !== allowed) return {error: 'document changed'};\n         return globalThis.__browserControls.layout(annotated === 'yes' ? null : selector);",
        Some(&args.end()), Some(WORLD), None,
    );
    let view = view.clone();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = async {
            let data = query
                .await
                .map_err(|_| "unavailable")?
                .to_json(0)
                .ok_or("unavailable")?;
            let value: serde_json::Value =
                serde_json::from_str(&data).map_err(|_| "unavailable")?;
            if let Some(error) = value.get("error").and_then(|e| e.as_str()) {
                return Err(error.to_owned());
            }
            let layout = serde_json::from_value(value).map_err(|_| "unavailable")?;
            let image = view
                .snapshot_future(SnapshotRegion::Visible, SnapshotOptions::NONE)
                .await
                .map_err(|_| "unavailable")?;
            let png = pixels::render(&image, layout, target.is_none())?;
            Ok(base64::engine::general_purpose::STANDARD.encode(png))
        }
        .await;
        answer(&reply, result);
    });
}

/// Replies with a base64 PNG of the view's visible viewport at full size.
fn capture_viewport(web_view: &WebView, reply: SyncSender<Result<String, String>>) {
    web_view.snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::NONE,
        gio::Cancellable::NONE,
        move |image| {
            let encoded = image
                .map_err(|error| error.to_string())
                .and_then(|image| super::encode_full_snapshot(&image))
                .map(|png| base64::engine::general_purpose::STANDARD.encode(png));
            answer(&reply, encoded);
        },
    );
}

/// About 256 MB of uncompressed pixels.
const MAX_DOCUMENT_PIXELS: f64 = 64_000_000.;

/// Replies with a base64 PNG of the whole document. WebKit paints it apart from
/// the view, so the page keeps its scroll position and size.
fn capture_document(view: &WebView, origin: &str, reply: SyncSender<Result<String, String>>) {
    let args = glib::VariantDict::new(None);
    args.insert("allowed", origin);
    let size = view.call_async_javascript_function_future(
        "if (self.origin !== allowed) return null;
         const root = document.scrollingElement ?? document.documentElement;
         return [root.scrollWidth, root.scrollHeight];",
        Some(&args.end()),
        Some(WORLD),
        None,
    );
    let view = view.clone();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = async {
            let size = size.await.map_err(|_| "unavailable")?;
            let size = size.to_json(0).ok_or("unavailable")?;
            let size: Option<[f64; 2]> = serde_json::from_str(&size).map_err(|_| "unavailable")?;
            let scale = view.zoom_level() * view.wpe_view().map_or(1., |view| view.scale());
            let [width, height] = size.ok_or("document changed")?.map(|side| side * scale);
            if width * height > MAX_DOCUMENT_PIXELS {
                return Err("page is too large for a full screenshot".to_owned());
            }
            let image = view
                .snapshot_future(SnapshotRegion::FullDocument, SnapshotOptions::NONE)
                .await
                .map_err(|error| error.to_string())?;
            if !covers(image.width(), width, scale) || !covers(image.height(), height, scale) {
                return Err("full screenshot is incomplete".to_owned());
            }
            let png = super::encode_full_snapshot(&image)?;
            Ok(base64::engine::general_purpose::STANDARD.encode(png))
        }
        .await;
        answer(&reply, result);
    });
}

/// Whether an image side holds a document side, which the page rounds to a CSS pixel.
fn covers(image: i32, document: f64, scale: f64) -> bool {
    f64::from(image) + scale.max(1.) >= document
}

#[cfg(test)]
mod fixture;

#[cfg(test)]
mod tests {
    use super::{
        ClickRect, KeyPress, Modifiers, click_point, covers, keyval, origin, page_operation_error,
        page_result, parse_key_press,
    };

    #[test]
    fn page_results_confirm_edits_and_return_only_string_reads() {
        let result = |operation, value| page_result(operation, value, None, 1.0);
        // The page script returns `true` after it fills or types.
        assert_eq!(result("fill", serde_json::json!(true)).unwrap(), "✓ Filled");
        assert_eq!(result("type", serde_json::json!(true)).unwrap(), "✓ Typed");
        assert_eq!(
            result("title", serde_json::json!("Atlas")).unwrap(),
            "Atlas"
        );
        assert_eq!(
            result("text", serde_json::json!(true)).unwrap_err(),
            "shared page returned a non-string result"
        );
        assert_eq!(
            result("click", serde_json::json!({})).unwrap_err(),
            "WPE page view is unavailable"
        );
    }

    #[test]
    fn page_operation_error_retains_operation_and_cause() {
        let cause = glib::Error::new(
            wpe_platform::ViewError::Failed,
            "Cannot destructure property 'resolve' of 'undefined'",
        );
        assert_eq!(
            page_operation_error("snapshot", &cause),
            "shared page operation failed: snapshot: Cannot destructure property 'resolve' of 'undefined'"
        );
        assert_eq!(
            page_operation_error("title", &cause),
            "shared page operation failed: title: Cannot destructure property 'resolve' of 'undefined'"
        );
    }

    #[test]
    fn origin_accepts_http_and_https_web_pages() {
        assert_eq!(
            origin("https://example.test/a"),
            Some("https://example.test".into())
        );
        assert_eq!(
            origin("http://example.test/a"),
            Some("http://example.test".into())
        );
        assert_eq!(
            origin("http://localhost:8080/a"),
            Some("http://localhost:8080".into())
        );
        assert_eq!(origin("file:///tmp/page"), None);
        assert_eq!(origin("ws://example.test/socket"), None);
    }

    #[test]
    fn click_uses_css_center_in_wpe_logical_pixels_at_page_zoom() {
        assert_eq!(
            click_point(
                ClickRect {
                    x: 10.0,
                    y: 20.0,
                    width: 40.0,
                    height: 20.0
                },
                1.25
            )
            .unwrap(),
            (37.5, 37.5)
        );
        assert!(
            click_point(
                ClickRect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 2.0
                },
                1.0
            )
            .is_err()
        );
        let error = |x: f64, height: f64, zoom: f64| {
            let rect = ClickRect {
                x,
                y: 0.0,
                width: 2.0,
                height,
            };
            click_point(rect, zoom).unwrap_err()
        };
        assert_eq!(
            error(f64::NAN, 2.0, 1.0),
            "click target rectangle is invalid"
        );
        assert_eq!(error(0.0, 0.0, 1.0), "Click target is not visible");
        assert_eq!(error(0.0, 2.0, 0.0), "Click target is not visible");
    }

    #[test]
    fn key_combinations_keep_every_plain_key() {
        let control = Modifiers::KEYBOARD_CONTROL;
        let shift = Modifiers::KEYBOARD_SHIFT;
        for (text, modifiers, key) in [
            ("+", Modifiers::empty(), "+"),
            ("a", Modifiers::empty(), "a"),
            ("Control+a", control, "a"),
            ("ctrl++", control, "+"),
            ("Shift+a", shift, "A"),
            ("shift+TAB", shift, "tab"),
            ("Control+Shift+F9", control | shift, "f9"),
            (
                "Alt+Super+k",
                Modifiers::KEYBOARD_ALT | Modifiers::KEYBOARD_META,
                "k",
            ),
            ("Control+Delete", control, "delete"),
        ] {
            let keyval = keyval(key).unwrap();
            let expected = KeyPress { modifiers, keyval };
            assert_eq!(parse_key_press(text), Some(expected), "{text}");
        }
    }

    #[test]
    fn unknown_and_clipboard_combinations_are_unsupported() {
        for text in [
            "",
            "++",
            "+a",
            "Hyper+a",
            "Control+",
            "Control+nokey",
            "Control++a",
            "Control+c",
            "ctrl+X",
            "Control+v",
            "Control+Shift+v",
            "Control+Alt+c",
            "Control+Insert",
            "Shift+Insert",
            "Shift+Delete",
        ] {
            assert_eq!(parse_key_press(text), None, "{text}");
        }
    }

    #[test]
    fn a_full_screenshot_may_differ_by_one_css_pixel() {
        assert!(covers(3000, 3000., 1.));
        assert!(covers(2400, 2999. * 0.8, 0.8));
        assert!(covers(4500, 3001. * 1.5, 1.5));
        assert!(!covers(2900, 3000., 1.));
    }

    #[test]
    fn press_maps_common_named_and_arbitrary_character_keys() {
        assert_eq!(keyval("Enter"), Some(0xff0d));
        assert_eq!(keyval("ArrowLeft"), Some(0xff51));
        assert_eq!(keyval("a"), Some(0x61));
        assert_eq!(keyval("é"), Some(0xe9));
        assert_eq!(keyval("ж"), Some(0x0100_0436));
        assert_eq!(keyval("not a key"), None);
        // F1..F35 map to consecutive keysyms; other numbers are not keys.
        assert_eq!(keyval("F1"), Some(0xffbe));
        assert_eq!(keyval("f35"), Some(0xffe0));
        assert_eq!(keyval("F0"), None);
        assert_eq!(keyval("F36"), None);
        // Printable Latin-1 keeps its code; controls use the Unicode keysym range.
        for (key, expected) in [
            (" ", 0x20),
            ("~", 0x7e),
            ("\u{a0}", 0xa0),
            ("ÿ", 0xff),
            ("\u{1f}", 0x0100_001f),
            ("\u{7f}", 0x0100_007f),
            ("\u{80}", 0x0100_0080),
        ] {
            assert_eq!(keyval(key), Some(expected), "{key:?}");
        }
    }
}
