//! Page-only commands for opted-in, non-private shared tabs.

use std::sync::mpsc::SyncSender;

use base64::Engine as _;
use url::Url;
use wpe_platform::{DisplayExt as _, Event, EventType, InputSource, Modifiers, ViewExt as _};
use wpe_webkit::{SnapshotOptions, SnapshotRegion, WebView, WebViewExt as _};

use crate::shared_tab::SharedCommand;

#[cfg(feature = "panels")]
pub(super) mod upload;

const WORLD: &str = "browser-shared-view";
const EVAL_WORLD: &str = "browser-cli-eval";

// Command values stay data in the isolated world. This code never builds JS
// source from a selector, key, or value.
const PAGE_OPERATION: &str = r#"
if (self.origin !== allowed) throw new Error('document origin changed');
const visible = element => {
    if (!(element instanceof Element) || !element.isConnected) return false;
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return style.display !== 'none' && style.visibility !== 'hidden'
        && Number(style.opacity) !== 0 && rect.width > 0 && rect.height > 0;
};
const label = element => (element.getAttribute('aria-label') || element.innerText
    || element.getAttribute('title') || '').trim().replace(/\s+/g, ' ').slice(0, 500);
const cssSelector = element => {
    if (element.id) {
        const selector = `#${CSS.escape(element.id)}`;
        if (document.querySelectorAll(selector).length === 1) return selector;
    }
    const parts = [];
    for (let current = element; current && current.nodeType === Node.ELEMENT_NODE;
         current = current.parentElement) {
        if (current === document.documentElement) { parts.unshift('html'); break; }
        const siblings = [...(current.parentElement?.children || [])]
            .filter(sibling => sibling.localName === current.localName);
        parts.unshift(`${current.localName}:nth-of-type(${siblings.indexOf(current) + 1})`);
    }
    return parts.join(' > ');
};
switch (operation) {
case 'url': return location.href;
case 'title': return document.title;
case 'eval': {
    const result = (0, eval)(target);
    return JSON.stringify(result ?? null);
}
case 'count': return String(document.querySelectorAll(target).length);
case 'text': return target ? (document.querySelector(target)?.innerText || '') : document.body.innerText;
case 'click': {
    const element = document.querySelector(target);
    if (!element) throw new Error('Element not found');
    element.scrollIntoView({behavior: 'instant', block: 'center', inline: 'center'});
    const rect = element.getBoundingClientRect();
    return {x: rect.x, y: rect.y, width: rect.width, height: rect.height};
}
case 'snapshot': {
    const controls = [...document.querySelectorAll(
        'a[href], button, input[type=button], input[type=submit], [role=button], [role=link]'
    )].filter(element => visible(element) && label(element));
    return JSON.stringify(controls.map(element => ({
        label: label(element),
        role: element.getAttribute('role') || (element.matches('a[href]') ? 'link' : 'button'),
        selector: cssSelector(element),
        disabled: Boolean(element.disabled || element.getAttribute('aria-disabled') === 'true'),
    })));
}
case 'fill':
case 'type': {
    const element = document.querySelector(target);
    if (!element) throw new Error('Element not found');
    element.focus();
    element.value = operation === 'type' ? element.value + value : value;
    element.dispatchEvent(new Event('input', {bubbles: true}));
    return true;
}
default: throw new Error('unsupported operation');
}
"#;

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
        #[cfg(feature = "panels")]
        SharedCommand::Upload(op) => upload::execute(web_view, &committed, op, reply),
        SharedCommand::RuntimeConsole => {
            read_runtime(web_view, "globalThis.__browserRuntime('console')", reply)
        }
        SharedCommand::RuntimeExceptions => {
            read_runtime(web_view, "globalThis.__browserRuntime('exceptions')", reply)
        }
        SharedCommand::Press(key) => send_key(web_view, &key, &reply),
        SharedCommand::Screenshot => capture_viewport(web_view, reply),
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
        SharedCommand::Snapshot => ("snapshot", String::new(), String::new()),
        SharedCommand::Count(selector) => ("count", selector, String::new()),
        SharedCommand::Click(selector) => ("click", selector, String::new()),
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
            .map_err(|_| format!("shared page operation failed: {operation}"))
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

fn page_result(
    operation: &str,
    value: serde_json::Value,
    view: Option<&wpe_platform::View>,
    zoom: f64,
) -> Result<String, String> {
    match operation {
        "click" => {
            let view = view.ok_or_else(|| "WPE page view is unavailable".to_owned())?;
            let rect: ClickRect = serde_json::from_value(value)
                .map_err(|_| "click target rectangle is invalid".to_owned())?;
            let (x, y) = click_point(rect, zoom)?;
            dispatch_click(view, x, y);
            Ok("✓ Clicked".into())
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
    for (event_type, count) in [(EventType::PointerDown, 1), (EventType::PointerUp, 0)] {
        let event = Event::pointer_button_new(
            event_type,
            view,
            InputSource::Mouse,
            0,
            Modifiers::empty(),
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
    let Some(keyval) = keyval(key) else {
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
            Modifiers::empty(),
            keycode,
            keyval,
        );
        view.event(&event);
    }
    answer(reply, Ok("✓ Pressed".into()));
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

fn origin(uri: &str) -> Option<String> {
    let url = Url::parse(uri).ok()?;
    match (url.scheme(), url.host_str()?) {
        ("https" | "http", _) => Some(url.origin().ascii_serialization()),
        _ => None,
    }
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

#[cfg(test)]
mod fixture;

#[cfg(test)]
mod tests {
    use super::{ClickRect, click_point, keyval, origin, page_result};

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
