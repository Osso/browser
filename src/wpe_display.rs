//! The WPE display and view WebKit renders through.
//!
//! WPE's headless types are final, and the headless view releases each
//! buffer on its own 60 Hz timer instead of when the compositor is done with
//! it. These subclasses of `WPEDisplay` and `WPEView` keep the headless
//! display's GPU setup (EGL and DRM come from an inner headless display, and
//! toplevels are headless toplevels) but hand every rendered buffer to the
//! [`presenter`](crate::presenter), which shows it on a Wayland surface.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_uint};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use gio::prelude::SettingsExt as _;
use glib::gobject_ffi;
use glib::prelude::*;
use glib::translate::{
    FromGlibPtrBorrow, FromGlibPtrFull, FromGlibPtrNone, IntoGlib as _, IntoGlibPtr, ToGlibPtr,
};
use gpui_kit::{CursorStyle, WindowAppearance};
use wpe_platform::{
    Clipboard, ClipboardContent, ClipboardExt as _, DisplayExt as _, SettingsHintingStyle,
    SettingsSource, SettingsSubpixelLayout, ffi,
};
use wpe_webkit::{WebView, WebViewExt as _};

use crate::presenter;

unsafe extern "C" {
    // Part of libWPEWebKit-2.0; the headless platform has no Rust binding.
    fn wpe_display_headless_new() -> *mut ffi::WPEDisplay;
    fn wpe_toplevel_headless_get_type() -> glib::ffi::GType;
}

/// Key of the inner headless display on our display object.
const INNER_DISPLAY: &CStr = c"browser-headless-display";

/// Creates and connects the display every `WebView` must use.
pub fn new_display() -> Result<wpe_platform::Display, String> {
    // SAFETY: returns a new reference we take ownership of.
    let inner: wpe_platform::Display =
        unsafe { FromGlibPtrFull::from_glib_full(wpe_display_headless_new()) };
    wpe_platform::DisplayExt::connect(&inner)
        .map_err(|error| format!("headless display: {error}"))?;
    let display = glib::Object::with_type(display_type())
        .downcast::<wpe_platform::Display>()
        .map_err(|_| "display subclass is not a WPEDisplay".to_string())?;
    // SAFETY: the object keeps the reference and drops it with itself.
    unsafe {
        gobject_ffi::g_object_set_data_full(
            display.as_ptr().cast(),
            INNER_DISPLAY.as_ptr(),
            IntoGlibPtr::<*mut ffi::WPEDisplay>::into_glib_ptr(inner).cast(),
            Some(unref_object),
        );
    }
    wpe_platform::DisplayExt::connect(&display).map_err(|error| format!("display: {error}"))?;
    apply_desktop_font_rendering(&display)?;
    // WebKit resolves its native pasteboard through the primary display,
    // not the display of the view. Keep it on our memory-only clipboard.
    display.set_primary();
    Ok(display)
}

const WEBSITE_DARK_MODE: &str = "/wpe-platform/dark-mode";
const FONT_ANTIALIAS: &str = "/wpe-platform/font-antialias";
const FONT_HINTING_STYLE: &str = "/wpe-platform/font-hinting-style";
const FONT_SUBPIXEL_LAYOUT: &str = "/wpe-platform/font-subpixel-layout";

#[derive(Debug, PartialEq)]
struct FontRendering {
    antialias: bool,
    hinting: SettingsHintingStyle,
    subpixel: SettingsSubpixelLayout,
}

/// Map the GNOME interface font keys, which GTK applications also follow.
/// WPE otherwise defaults to grayscale antialiasing.
fn font_rendering(antialiasing: &str, hinting: &str, order: &str) -> FontRendering {
    let subpixel = match (antialiasing, order) {
        ("rgba", "rgb") => SettingsSubpixelLayout::Rgb,
        ("rgba", "bgr") => SettingsSubpixelLayout::Bgr,
        ("rgba", "vrgb") => SettingsSubpixelLayout::Vrgb,
        ("rgba", "vbgr") => SettingsSubpixelLayout::Vbgr,
        _ => SettingsSubpixelLayout::None,
    };
    let hinting = match hinting {
        "none" => SettingsHintingStyle::None,
        "medium" => SettingsHintingStyle::Medium,
        "full" => SettingsHintingStyle::Full,
        _ => SettingsHintingStyle::Slight,
    };
    FontRendering {
        antialias: antialiasing != "none",
        hinting,
        subpixel,
    }
}

fn desktop_font_rendering() -> Option<FontRendering> {
    let schema =
        gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.interface", true)?;
    let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
    let key = |name: &str| settings.string(name);
    Some(font_rendering(
        &key("font-antialiasing"),
        &key("font-hinting"),
        &key("font-rgba-order"),
    ))
}

fn apply_desktop_font_rendering(display: &wpe_platform::Display) -> Result<(), String> {
    let Some(rendering) = desktop_font_rendering() else {
        return Ok(());
    };
    let settings = display.settings().ok_or("WPE display has no settings")?;
    let source = SettingsSource::Platform;
    settings
        .set_boolean(FONT_ANTIALIAS, rendering.antialias, source)
        .and_then(|()| {
            settings.set_byte(
                FONT_HINTING_STYLE,
                rendering.hinting.into_glib() as u8,
                source,
            )
        })
        .and_then(|()| {
            settings.set_byte(
                FONT_SUBPIXEL_LAYOUT,
                rendering.subpixel.into_glib() as u8,
                source,
            )
        })
        .map_err(|error| format!("font rendering settings: {error}"))
}

/// Update the system appearance for every page on this display.
pub fn set_website_appearance(
    display: &wpe_platform::Display,
    appearance: WindowAppearance,
) -> Result<(), String> {
    let settings = display.settings().ok_or("WPE display has no settings")?;
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    settings
        .set_boolean(WEBSITE_DARK_MODE, dark, SettingsSource::Platform)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod font_rendering_tests {
    use super::{
        FontRendering, SettingsHintingStyle as Hinting, SettingsSubpixelLayout as Layout,
        font_rendering,
    };

    #[test]
    fn desktop_font_keys_select_webkit_antialiasing_hinting_and_subpixel_order() {
        let rendering = |antialias, hinting, subpixel| FontRendering {
            antialias,
            hinting,
            subpixel,
        };
        let cases = [
            (
                ("rgba", "slight", "rgb"),
                rendering(true, Hinting::Slight, Layout::Rgb),
            ),
            (
                ("rgba", "full", "bgr"),
                rendering(true, Hinting::Full, Layout::Bgr),
            ),
            (
                ("rgba", "medium", "vrgb"),
                rendering(true, Hinting::Medium, Layout::Vrgb),
            ),
            (
                ("rgba", "none", "vbgr"),
                rendering(true, Hinting::None, Layout::Vbgr),
            ),
            // GNOME's "rgba" order names no subpixel geometry.
            (
                ("rgba", "slight", "rgba"),
                rendering(true, Hinting::Slight, Layout::None),
            ),
            (
                ("grayscale", "slight", "rgb"),
                rendering(true, Hinting::Slight, Layout::None),
            ),
            (
                ("none", "full", "rgb"),
                rendering(false, Hinting::Full, Layout::None),
            ),
        ];
        for ((antialiasing, hinting, order), expected) in cases {
            assert_eq!(
                font_rendering(antialiasing, hinting, order),
                expected,
                "{antialiasing} {hinting} {order}"
            );
        }
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn website_appearance_updates_display_preference_and_notifies_changes() {
        let display = glib::Object::with_type(display_type())
            .downcast::<wpe_platform::Display>()
            .unwrap();
        let settings = display.settings().unwrap();
        let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = changes.clone();
        settings.connect_changed(Some(WEBSITE_DARK_MODE), move |_, key, value| {
            assert_eq!(key, WEBSITE_DARK_MODE);
            observed.borrow_mut().push(value.get::<bool>().unwrap());
        });
        for (appearance, expected) in [
            (WindowAppearance::Dark, true),
            (WindowAppearance::VibrantDark, true),
            (WindowAppearance::Light, false),
            (WindowAppearance::VibrantLight, false),
        ] {
            set_website_appearance(&display, appearance).unwrap();
            let value = settings.value(WEBSITE_DARK_MODE).unwrap();
            assert_eq!(value.get::<bool>(), Some(expected));
        }
        assert_eq!(&*changes.borrow(), &[true, false]);
    }
}

/// Temporary native clipboard content for one deliberate paste. The display
/// remains disconnected from the system clipboard at all other times.
/// The deadline clears the data even if a WebProcess never replies.
const PASTE_DEADLINE: Duration = Duration::from_secs(1);

pub struct PasteClipboard {
    clipboard: Clipboard,
    change_count: i64,
}

impl PasteClipboard {
    pub fn stage(display: &wpe_platform::Display, text: Option<String>) -> Option<Self> {
        let clipboard = display.clipboard()?;
        let content = text.and_then(plain_text_content);
        clipboard.set_content(content.as_ref());
        content?;
        let staged = Self {
            change_count: clipboard.change_count(),
            clipboard,
        };
        let (clipboard, count) = (staged.clipboard.clone(), staged.change_count);
        glib::timeout_add_local_once(PASTE_DEADLINE, move || clear_clipboard(&clipboard, count));
        Some(staged)
    }

    pub fn clear_after_web_process_reply(&self, web_view: &WebView) {
        let (clipboard, count) = (self.clipboard.clone(), self.change_count);
        // Validation of SelectAll has no editing side effects. WebKit sends
        // it as a native async command, after the editing command or key
        // event. For a queued key or a separate frame process it may arrive
        // early; fail closed instead of keeping clipboard data available.
        web_view.can_execute_editing_command("SelectAll", gio::Cancellable::NONE, move |_| {
            clear_clipboard(&clipboard, count);
        });
    }
}

impl Drop for PasteClipboard {
    fn drop(&mut self) {
        clear_clipboard(&self.clipboard, self.change_count);
    }
}

fn plain_text_content(text: String) -> Option<ClipboardContent> {
    if text.contains('\0') {
        log::warn!("Cannot stage clipboard text containing a NUL character");
        return None;
    }
    let content = ClipboardContent::new();
    content.set_text(&text);
    Some(content)
}

fn clear_clipboard(clipboard: &Clipboard, change_count: i64) {
    // A later native copy or paste may already have replaced this content.
    if clipboard.change_count() == change_count {
        clipboard.set_content(None);
    }
}

/// Observe one deliberate copy/cut without reading previous clipboard content.
/// A WPE clipboard is display-wide, so it has no originating-view metadata.
/// The engine arms this observer only for native clipboard-writing gestures.
pub struct CopyClipboard {
    clipboard: Clipboard,
    signal: Option<glib::SignalHandlerId>,
    armed: Rc<Cell<bool>>,
}

impl CopyClipboard {
    pub fn watch(
        display: &wpe_platform::Display,
        publish: impl Fn(String) + 'static,
    ) -> Option<Self> {
        let clipboard = display.clipboard()?;
        let armed = Rc::new(Cell::new(true));
        let pending = armed.clone();
        let signal = clipboard.connect_change_count_notify(move |clipboard| {
            if pending.get()
                && let Some(text) = external_plain_text(clipboard)
            {
                pending.set(false);
                publish(text);
            }
        });
        let deadline = armed.clone();
        glib::timeout_add_local_once(PASTE_DEADLINE, move || deadline.set(false));
        Some(Self {
            clipboard,
            signal: Some(signal),
            armed,
        })
    }

    pub fn cancel_after_web_process_reply(&self, web_view: &WebView) {
        let armed = self.armed.clone();
        web_view.can_execute_editing_command("SelectAll", gio::Cancellable::NONE, move |_| {
            armed.set(false);
        });
    }
}

impl Drop for CopyClipboard {
    fn drop(&mut self) {
        if let Some(signal) = self.signal.take() {
            self.clipboard.disconnect(signal);
        }
    }
}

thread_local! {
    /// Change count of the last clipboard content that was exported.
    static EXPORTED_CHANGE: Cell<Option<i64>> = const { Cell::new(None) };
}

/// The plain text of a copy that a page reports as complete. WebKit also
/// reports success for a canceled copy, which leaves older content in place.
pub fn copied_text(display: &wpe_platform::Display) -> Option<String> {
    let clipboard = display.clipboard()?;
    if EXPORTED_CHANGE.get() == Some(clipboard.change_count()) {
        return None;
    }
    external_plain_text(&clipboard)
}

fn external_plain_text(clipboard: &Clipboard) -> Option<String> {
    // The WPE content stores text separately from its arbitrary MIME byte map.
    // Read via the clipboard so both forms use WPE's native format conversion.
    clipboard.content()?;
    let bytes = clipboard
        .read_bytes("text/plain;charset=utf-8")
        .or_else(|| clipboard.read_bytes("text/plain"))?;
    let text = std::str::from_utf8(bytes.as_ref()).ok()?;
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    EXPORTED_CHANGE.set(Some(clipboard.change_count()));
    Some(text.to_owned())
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    #[test]
    fn deliberate_paste_content_is_temporary_and_old_cleanup_cannot_clear_new_text() {
        let display = new_display().unwrap();
        let clipboard = display.clipboard().unwrap();
        let old_paste = PasteClipboard::stage(&display, Some("first".into())).unwrap();
        let current_paste = PasteClipboard::stage(&display, Some("café\nsecond".into())).unwrap();
        drop(old_paste);
        for format in ["text/plain", "text/plain;charset=utf-8"] {
            let bytes = clipboard.read_bytes(format).unwrap();
            assert_eq!(bytes.as_ref(), "café\nsecond".as_bytes());
        }
        drop(current_paste);
        assert!(clipboard.read_bytes("text/plain").is_none());
        assert!(clipboard.content().is_none());
        check_copy_observer(&display, &clipboard);
    }

    #[test]
    fn staging_nothing_or_nul_text_clears_the_clipboard() {
        let display = new_display().unwrap();
        let clipboard = display.clipboard().unwrap();
        for text in [None, Some("before\0after".to_owned())] {
            let earlier = plain_text_content("earlier".into()).unwrap();
            clipboard.set_content(Some(&earlier));
            assert!(PasteClipboard::stage(&display, text).is_none());
            assert!(clipboard.content().is_none());
        }
    }

    fn check_copy_observer(display: &wpe_platform::Display, clipboard: &Clipboard) {
        let copied = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = copied.clone();
        let old_text = plain_text_content("stale".into()).unwrap();
        clipboard.set_content(Some(&old_text));
        let watch =
            CopyClipboard::watch(display, move |text| sink.borrow_mut().push(text)).unwrap();
        assert!(copied.borrow().is_empty());
        clipboard.set_content(None);
        let html = ClipboardContent::new();
        html.set_bytes(
            "text/html",
            &glib::Bytes::from_static(b"<b>private markup</b>"),
        );
        clipboard.set_content(Some(&html));
        let empty = plain_text_content(String::new()).unwrap();
        clipboard.set_content(Some(&empty));
        assert!(copied.borrow().is_empty());
        let offered = plain_text_content("page-authored café\ntext".into()).unwrap();
        clipboard.set_content(Some(&offered));
        assert_eq!(
            external_plain_text(clipboard).as_deref(),
            Some("page-authored café\ntext")
        );
        assert_eq!(&*copied.borrow(), &["page-authored café\ntext"]);
        clipboard.set_content(Some(&old_text));
        assert_eq!(copied.borrow().len(), 1);
        drop(watch);
        let sink = copied.clone();
        let canceled =
            CopyClipboard::watch(display, move |text| sink.borrow_mut().push(text)).unwrap();
        drop(canceled);
        let paste = PasteClipboard::stage(display, Some("private staged paste".into())).unwrap();
        drop(paste);
        assert_eq!(copied.borrow().len(), 1);
    }
}

unsafe extern "C" fn unref_object(object: glib::ffi::gpointer) {
    // SAFETY: only used as the destroy notify of an owned GObject reference.
    unsafe { gobject_ffi::g_object_unref(object.cast()) }
}

fn display_type() -> glib::Type {
    static TYPE: OnceLock<glib::Type> = OnceLock::new();
    *TYPE.get_or_init(|| {
        // SAFETY: plain GType lookup.
        let parent = unsafe { ffi::wpe_display_get_type() };
        register_subclass(parent, c"BrowserWPEDisplay", display_class_init)
    })
}

fn view_type() -> glib::Type {
    static TYPE: OnceLock<glib::Type> = OnceLock::new();
    *TYPE.get_or_init(|| {
        // SAFETY: plain GType lookup.
        let parent = unsafe { ffi::wpe_view_get_type() };
        register_subclass(parent, c"BrowserWPEView", view_class_init)
    })
}

/// Registers a subclass that only overrides class vfuncs, so its class and
/// instance structs are the parent's.
fn register_subclass(
    parent: glib::ffi::GType,
    name: &CStr,
    class_init: unsafe extern "C" fn(glib::ffi::gpointer, glib::ffi::gpointer),
) -> glib::Type {
    // SAFETY: `query` is filled by GLib; the registration only reads it.
    unsafe {
        let mut query = std::mem::zeroed::<gobject_ffi::GTypeQuery>();
        gobject_ffi::g_type_query(parent, &mut query);
        assert_ne!(query.type_, 0, "{name:?}: parent type is not registered");
        let gtype = gobject_ffi::g_type_register_static_simple(
            parent,
            name.as_ptr(),
            query.class_size,
            Some(class_init),
            query.instance_size,
            None,
            0,
        );
        assert_ne!(gtype, 0, "{name:?}: type registration failed");
        glib::translate::from_glib(gtype)
    }
}

unsafe extern "C" fn display_class_init(class: glib::ffi::gpointer, _: glib::ffi::gpointer) {
    // SAFETY: GLib passes our class struct, which is a WPEDisplayClass.
    let class = unsafe { &mut *class.cast::<ffi::WPEDisplayClass>() };
    class.connect = Some(display_connect);
    class.create_view = Some(display_create_view);
    class.create_toplevel = Some(display_create_toplevel);
    class.get_egl_display = Some(display_get_egl_display);
    class.get_drm_device = Some(display_get_drm_device);
}

unsafe extern "C" fn view_class_init(class: glib::ffi::gpointer, _: glib::ffi::gpointer) {
    // SAFETY: GLib passes our class struct, which is a WPEViewClass.
    let class = unsafe { &mut *class.cast::<ffi::WPEViewClass>() };
    class.render_buffer = Some(view_render_buffer);
    class.buffers_changed = Some(view_buffers_changed);
    class.set_cursor_from_name = Some(view_set_cursor_from_name);
}

#[cfg(test)]
mod cursor_tests {
    use super::*;
    use wpe_platform::ViewExt as _;

    #[test]
    fn named_cursor_requests_are_delivered_to_their_view_observer() {
        let display = glib::Object::with_type(display_type())
            .downcast::<wpe_platform::Display>()
            .unwrap();
        let view = glib::Object::builder_with_type(view_type())
            .property("display", &display)
            .build()
            .downcast::<wpe_platform::View>()
            .unwrap();
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let output = seen.clone();
        connect_cursor(&view, move |cursor| output.borrow_mut().push(cursor));
        for name in [
            "pointer",
            "crosshair",
            "text",
            "grab",
            "ew-resize",
            "default",
        ] {
            view.set_cursor_from_name(name);
        }
        assert_eq!(
            *seen.borrow(),
            [
                CursorStyle::PointingHand,
                CursorStyle::Crosshair,
                CursorStyle::IBeam,
                CursorStyle::OpenHand,
                CursorStyle::ResizeLeftRight,
                CursorStyle::Arrow
            ]
        );
    }

    #[test]
    fn every_css_cursor_name_maps_to_its_gpui_style() {
        use CursorStyle::*;
        let cases = [
            ("vertical-text", IBeamCursorForVerticalLayout),
            ("grabbing", ClosedHand),
            ("w-resize", ResizeLeft),
            ("e-resize", ResizeRight),
            ("n-resize", ResizeUp),
            ("s-resize", ResizeDown),
            ("ns-resize", ResizeUpDown),
            ("ne-resize", ResizeUpRightDownLeft),
            ("sw-resize", ResizeUpRightDownLeft),
            ("nesw-resize", ResizeUpRightDownLeft),
            ("nw-resize", ResizeUpLeftDownRight),
            ("se-resize", ResizeUpLeftDownRight),
            ("nwse-resize", ResizeUpLeftDownRight),
            ("col-resize", ResizeColumn),
            ("row-resize", ResizeRow),
            ("not-allowed", OperationNotAllowed),
            ("no-drop", OperationNotAllowed),
            ("alias", DragLink),
            ("copy", DragCopy),
            ("context-menu", ContextualMenu),
            // Unsupported names, including case variants, fall back to the arrow.
            ("wait", Arrow),
            ("Pointer", Arrow),
        ];
        for (name, expected) in cases {
            assert_eq!(named_cursor(name), expected, "{name}");
        }
    }
}

const CURSOR_OBSERVER: &str = "browser-cursor-observer";
type CursorObserver = Box<dyn Fn(CursorStyle)>;

pub fn connect_cursor(view: &wpe_platform::View, observer: impl Fn(CursorStyle) + 'static) {
    let observer: CursorObserver = Box::new(observer);
    // SAFETY: This private key stores only CursorObserver and is owned by the view.
    unsafe { view.set_data(CURSOR_OBSERVER, observer) };
}

unsafe extern "C" fn view_set_cursor_from_name(view: *mut ffi::WPEView, name: *const c_char) {
    // SAFETY: WPE supplies a live view and a null-terminated cursor name.
    let (view, name) = unsafe {
        (
            wpe_platform::View::from_glib_borrow(view),
            CStr::from_ptr(name),
        )
    };
    let Ok(name) = name.to_str() else { return };
    let cursor = named_cursor(name);
    // SAFETY: The data has the registered type and stays alive for this view callback.
    if let Some(observer) = unsafe { view.data::<CursorObserver>(CURSOR_OBSERVER) } {
        unsafe { observer.as_ref()(cursor) };
    }
}

pub(crate) fn named_cursor(name: &str) -> CursorStyle {
    match name {
        "default" => CursorStyle::Arrow,
        "pointer" => CursorStyle::PointingHand,
        "text" => CursorStyle::IBeam,
        "vertical-text" => CursorStyle::IBeamCursorForVerticalLayout,
        "crosshair" => CursorStyle::Crosshair,
        "grab" => CursorStyle::OpenHand,
        "grabbing" => CursorStyle::ClosedHand,
        "w-resize" => CursorStyle::ResizeLeft,
        "e-resize" => CursorStyle::ResizeRight,
        "ew-resize" => CursorStyle::ResizeLeftRight,
        "n-resize" => CursorStyle::ResizeUp,
        "s-resize" => CursorStyle::ResizeDown,
        "ns-resize" => CursorStyle::ResizeUpDown,
        "ne-resize" | "sw-resize" | "nesw-resize" => CursorStyle::ResizeUpRightDownLeft,
        "nw-resize" | "se-resize" | "nwse-resize" => CursorStyle::ResizeUpLeftDownRight,
        "col-resize" => CursorStyle::ResizeColumn,
        "row-resize" => CursorStyle::ResizeRow,
        "not-allowed" | "no-drop" => CursorStyle::OperationNotAllowed,
        "alias" => CursorStyle::DragLink,
        "copy" => CursorStyle::DragCopy,
        "context-menu" => CursorStyle::ContextualMenu,
        _ => CursorStyle::Arrow,
    }
}

fn inner_display(display: *mut ffi::WPEDisplay) -> *mut ffi::WPEDisplay {
    // SAFETY: set in `new_display` before `connect`, kept for the object's life.
    unsafe { gobject_ffi::g_object_get_data(display.cast(), INNER_DISPLAY.as_ptr()).cast() }
}

unsafe extern "C" fn display_connect(
    _: *mut ffi::WPEDisplay,
    _: *mut *mut glib::ffi::GError,
) -> glib::ffi::gboolean {
    glib::ffi::GTRUE
}

unsafe extern "C" fn display_create_view(display: *mut ffi::WPEDisplay) -> *mut ffi::WPEView {
    new_with_display(view_type(), display).cast()
}

unsafe extern "C" fn display_create_toplevel(
    display: *mut ffi::WPEDisplay,
    _max_views: c_uint,
) -> *mut ffi::WPEToplevel {
    // SAFETY: plain GType lookup.
    let toplevel = unsafe { glib::translate::from_glib(wpe_toplevel_headless_get_type()) };
    new_with_display(toplevel, display).cast()
}

/// A new full reference to an object of `gtype` whose `display` is `display`.
fn new_with_display(gtype: glib::Type, display: *mut ffi::WPEDisplay) -> *mut gobject_ffi::GObject {
    // SAFETY: GLib passes a live display.
    let display: wpe_platform::Display = unsafe { FromGlibPtrNone::from_glib_none(display) };
    glib::Object::builder_with_type(gtype)
        .property("display", display)
        .build()
        .into_glib_ptr()
}

unsafe extern "C" fn display_get_egl_display(
    display: *mut ffi::WPEDisplay,
    error: *mut *mut glib::ffi::GError,
) -> glib::ffi::gpointer {
    // SAFETY: the inner display lives as long as ours.
    unsafe { ffi::wpe_display_get_egl_display(inner_display(display), error) }
}

unsafe extern "C" fn display_get_drm_device(
    display: *mut ffi::WPEDisplay,
) -> *mut ffi::WPEDRMDevice {
    // SAFETY: the inner display lives as long as ours.
    unsafe { ffi::wpe_display_get_drm_device(inner_display(display)) }
}

unsafe extern "C" fn view_render_buffer(
    view: *mut ffi::WPEView,
    buffer: *mut ffi::WPEBuffer,
    damage: *const ffi::WPERectangle,
    n_damage: c_uint,
    error: *mut *mut glib::ffi::GError,
) -> glib::ffi::gboolean {
    // SAFETY: WebKit passes a live view and buffer, and `n_damage` rects.
    let (view, buffer, damage) = unsafe {
        let damage = match damage.is_null() {
            true => &[][..],
            false => std::slice::from_raw_parts(damage, n_damage as usize),
        };
        (
            wpe_platform::View::from_glib_borrow(view),
            wpe_platform::Buffer::from_glib_borrow(buffer),
            damage,
        )
    };
    match presenter::render(&view, &buffer, damage) {
        Ok(()) => glib::ffi::GTRUE,
        Err(message) => {
            let failure = glib::Error::new(wpe_platform::ViewError::Failed, &message);
            if !error.is_null() {
                // SAFETY: WebKit owns the returned error.
                unsafe { *error = failure.into_glib_ptr() };
            }
            glib::ffi::GFALSE
        }
    }
}

unsafe extern "C" fn view_buffers_changed(
    view: *mut ffi::WPEView,
    buffers: *mut *mut ffi::WPEBuffer,
    n_buffers: c_uint,
) {
    // SAFETY: WebKit passes a live view and `n_buffers` buffers.
    let (view, buffers) = unsafe {
        let buffers = match buffers.is_null() {
            true => &[][..],
            false => std::slice::from_raw_parts(buffers, n_buffers as usize),
        };
        (wpe_platform::View::from_glib_borrow(view), buffers)
    };
    let current: Vec<usize> = buffers.iter().map(|buffer| *buffer as usize).collect();
    presenter::buffers_changed(&view, &current);
}

/// The key a buffer has in [`view_buffers_changed`]'s list.
pub fn buffer_key(buffer: &wpe_platform::Buffer) -> usize {
    let pointer: *mut ffi::WPEBuffer = buffer.to_glib_none().0;
    pointer as usize
}

/// The key a view's presenter target has.
pub fn view_key(view: &wpe_platform::View) -> usize {
    let pointer: *mut ffi::WPEView = view.to_glib_none().0;
    pointer as usize
}
