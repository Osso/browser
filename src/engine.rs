//! WPE WebKit on its own thread.
//!
//! WebKit's UI-process objects live on the thread that first uses them and
//! run from that thread's GLib main loop. This thread owns the default GLib
//! context, every `WebView`, and a headless `WPEDisplay` whose views render
//! offscreen. The GPUI thread talks to it with [`Command`]s and receives
//! [`Event`]s; neither side polls the other.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use glib::prelude::*;
use glib::translate::from_glib_full;
use wpe_platform::{BufferExt as _, DisplayExt as _, ToplevelExt as _, ViewExt as _};
use wpe_webkit::{NetworkSession, WebView, WebViewExt as _};

use crate::input::PageInput;
use crate::stats::FrameStats;

pub type TabId = u64;

#[derive(Debug)]
pub enum Command {
    Open {
        tab: TabId,
        container: usize,
    },
    Close(TabId),
    Load {
        tab: TabId,
        url: String,
    },
    /// Maps `tab`'s view and unmaps the previously active one.
    Activate(TabId),
    /// The page area, in logical pixels, and the window's scale factor.
    Resize {
        width: u32,
        height: u32,
        scale: f64,
    },
    Input {
        tab: TabId,
        input: PageInput,
    },
    Focus {
        tab: TabId,
        focused: bool,
    },
}

/// Pixels in BGRA byte order, premultiplied, rows packed at `width * 4`.
#[derive(Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageCursor {
    Default,
    Pointer,
    Text,
}

#[derive(Debug)]
pub enum Event {
    Frame {
        tab: TabId,
        frame: Frame,
    },
    Title {
        tab: TabId,
        title: String,
    },
    Uri {
        tab: TabId,
        uri: String,
    },
    Cursor {
        tab: TabId,
        cursor: PageCursor,
    },
    /// The engine could not start or hit an unrecoverable error.
    Failed(String),
}

/// Handle to the engine thread. Dropping it stops the thread.
pub struct Engine {
    commands: UnboundedSender<Command>,
}

impl Engine {
    /// Starts the engine with one ephemeral network session per container.
    pub fn start(containers: usize) -> (Self, UnboundedReceiver<Event>) {
        let (commands, command_rx) = unbounded();
        let (events, event_rx) = unbounded();
        std::thread::Builder::new()
            .name("webkit".into())
            .spawn(move || run_engine(containers, command_rx, events))
            .expect("spawn webkit thread");
        (Self { commands }, event_rx)
    }

    pub fn send(&self, command: Command) {
        // The thread only exits once this handle is dropped, or after it has
        // reported `Event::Failed`.
        if self.commands.unbounded_send(command).is_err() {
            log::error!("webkit thread is gone; command dropped");
        }
    }
}

/// Reports the engine thread's death to the window if it unwinds.
struct PanicReporter(UnboundedSender<Event>);

impl Drop for PanicReporter {
    fn drop(&mut self) {
        if std::thread::panicking() {
            report_failure(&self.0, "the WebKit thread panicked; see the log".into());
        }
    }
}

fn run_engine(
    containers: usize,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<Event>,
) {
    let _reporter = PanicReporter(events.clone());
    let context = glib::MainContext::default();
    let _owner = match context.acquire() {
        Ok(guard) => guard,
        Err(error) => return report_failure(&events, format!("GLib context busy: {error}")),
    };
    let mut state = match EngineState::new(containers, events.clone()) {
        Ok(state) => state,
        Err(error) => return report_failure(&events, error),
    };
    let main_loop = glib::MainLoop::new(Some(&context), false);
    let quit = main_loop.clone();
    context.spawn_local(async move {
        while let Some(command) = commands.next().await {
            state.handle(command);
        }
        quit.quit();
    });
    main_loop.run();
}

fn report_failure(events: &UnboundedSender<Event>, message: String) {
    log::error!("webkit engine: {message}");
    let _ = events.unbounded_send(Event::Failed(message));
}

unsafe extern "C" {
    // Part of libWPEWebKit-2.0; the headless platform has no Rust binding.
    fn wpe_display_headless_new() -> *mut wpe_platform::ffi::WPEDisplay;
}

struct EngineTab {
    web_view: WebView,
    view: wpe_platform::View,
}

struct EngineState {
    display: wpe_platform::Display,
    keycodes: Keycodes,
    sessions: Vec<NetworkSession>,
    tabs: HashMap<TabId, EngineTab>,
    active: Option<TabId>,
    size: (i32, i32),
    scale: f64,
    events: UnboundedSender<Event>,
}

impl EngineState {
    fn new(containers: usize, events: UnboundedSender<Event>) -> Result<Self, String> {
        // SAFETY: returns a new reference to a WPEDisplay we take ownership of.
        let display: wpe_platform::Display = unsafe { from_glib_full(wpe_display_headless_new()) };
        wpe_platform::DisplayExt::connect(&display)
            .map_err(|error| format!("headless display: {error}"))?;
        Ok(Self {
            keycodes: Keycodes::new(&display),
            display,
            sessions: (0..containers)
                .map(|_| NetworkSession::new_ephemeral())
                .collect(),
            tabs: HashMap::new(),
            active: None,
            size: (800, 600),
            scale: 1.0,
            events,
        })
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Open { tab, container } => self.open(tab, container),
            Command::Close(tab) => self.close(tab),
            Command::Load { tab, url } => self.with_tab(tab, |t| t.web_view.load_uri(&url)),
            Command::Activate(tab) => self.activate(tab),
            Command::Resize {
                width,
                height,
                scale,
            } => self.resize(width as i32, height as i32, scale),
            Command::Input { tab, input } => {
                let input = self.keycodes.fill(input);
                self.with_tab(tab, |t| dispatch_input(&t.view, input))
            }
            Command::Focus { tab, focused } => self.with_tab(tab, |t| match focused {
                true => t.view.focus_in(),
                false => t.view.focus_out(),
            }),
        }
    }

    fn with_tab(&self, tab: TabId, f: impl FnOnce(&EngineTab)) {
        match self.tabs.get(&tab) {
            Some(engine_tab) => f(engine_tab),
            None => log::warn!("webkit engine: no tab {tab}"),
        }
    }

    fn open(&mut self, tab: TabId, container: usize) {
        let Some(session) = self.sessions.get(container) else {
            log::error!("webkit engine: no container {container}");
            return;
        };
        let web_view = WebView::builder()
            .display(&self.display)
            .network_session(session)
            .build();
        let Some(view) = web_view.wpe_view() else {
            report_failure(&self.events, "WebView has no WPEView".into());
            return;
        };
        connect_signals(tab, &web_view, &view, &self.events);
        if let Some(toplevel) = view.toplevel() {
            toplevel.scale_changed(self.scale);
            toplevel.resize(self.size.0, self.size.1);
        }
        view.unmap();
        self.tabs.insert(tab, EngineTab { web_view, view });
    }

    fn close(&mut self, tab: TabId) {
        if let Some(engine_tab) = self.tabs.remove(&tab) {
            engine_tab.web_view.try_close();
        }
        if self.active == Some(tab) {
            self.active = None;
        }
    }

    fn activate(&mut self, tab: TabId) {
        if let Some(previous) = self.active.and_then(|id| self.tabs.get(&id)) {
            previous.view.unmap();
        }
        self.active = Some(tab);
        self.with_tab(tab, |t| t.view.map());
    }

    fn resize(&mut self, width: i32, height: i32, scale: f64) {
        self.size = (width.max(1), height.max(1));
        self.scale = scale;
        for engine_tab in self.tabs.values() {
            if let Some(toplevel) = engine_tab.view.toplevel() {
                toplevel.scale_changed(scale);
                toplevel.resize(self.size.0, self.size.1);
            }
        }
    }
}

fn connect_signals(
    tab: TabId,
    web_view: &WebView,
    view: &wpe_platform::View,
    events: &UnboundedSender<Event>,
) {
    let tx = events.clone();
    web_view.connect_title_notify(move |web_view| {
        let title = web_view.title().map(String::from).unwrap_or_default();
        let _ = tx.unbounded_send(Event::Title { tab, title });
    });
    let tx = events.clone();
    web_view.connect_uri_notify(move |web_view| {
        let uri = web_view.uri().map(String::from).unwrap_or_default();
        let _ = tx.unbounded_send(Event::Uri { tab, uri });
    });
    let tx = events.clone();
    web_view.connect_mouse_target_changed(move |_, hit, _| {
        let cursor = if hit.context_is_link() {
            PageCursor::Pointer
        } else if hit.context_is_editable() {
            PageCursor::Text
        } else {
            PageCursor::Default
        };
        let _ = tx.unbounded_send(Event::Cursor { tab, cursor });
    });
    let tx = events.clone();
    let stats = RefCell::new(FrameStats::new("webkit readback"));
    view.connect_buffer_rendered(move |_, buffer| {
        let started = Instant::now();
        match read_frame(buffer) {
            Ok(frame) => {
                stats.borrow_mut().record(started.elapsed());
                let _ = tx.unbounded_send(Event::Frame { tab, frame });
            }
            Err(error) => log::error!("webkit engine: tab {tab} frame: {error}"),
        }
    });
}

/// DRM fourccs of the formats whose bytes are B, G, R, A/X in memory.
const DRM_FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");

#[derive(Clone, Copy, Debug, PartialEq)]
enum Alpha {
    /// The fourth byte is real alpha.
    Present,
    /// The fourth byte is padding (XRGB); the frame is opaque.
    Ignored,
}

/// How to read a buffer's bytes as BGRA. SHM buffers are always ARGB8888.
fn buffer_alpha(buffer: &wpe_platform::Buffer) -> Result<Alpha, String> {
    let Some(dmabuf) = buffer.downcast_ref::<wpe_platform::BufferDMABuf>() else {
        return Ok(Alpha::Present);
    };
    match dmabuf.format() {
        DRM_FORMAT_XRGB8888 => Ok(Alpha::Ignored),
        DRM_FORMAT_ARGB8888 => Ok(Alpha::Present),
        other => Err(format!(
            "unsupported DMA-BUF format {:?}",
            fourcc_name(other)
        )),
    }
}

fn fourcc_name(fourcc: u32) -> String {
    String::from_utf8_lossy(&fourcc.to_le_bytes()).into_owned()
}

fn read_frame(buffer: &wpe_platform::Buffer) -> Result<Frame, String> {
    let alpha = buffer_alpha(buffer)?;
    let pixels = buffer.import_to_pixels().map_err(|e| e.to_string())?;
    let (width, height) = (buffer.width() as u32, buffer.height() as u32);
    let bgra = pack_rows(&pixels, width, height, alpha)?;
    Ok(Frame {
        width,
        height,
        bgra,
    })
}

/// Copies `height` rows of `width * 4` bytes out of `pixels`, whose rows may
/// be padded to a larger stride. Padding alpha bytes become opaque.
fn pack_rows(pixels: &[u8], width: u32, height: u32, alpha: Alpha) -> Result<Vec<u8>, String> {
    let row = width as usize * 4;
    let rows = height as usize;
    if rows == 0 || row == 0 {
        return Err(format!("empty frame {width}x{height}"));
    }
    let stride = pixels.len() / rows;
    if stride < row {
        return Err(format!(
            "{} bytes is too small for {width}x{height}",
            pixels.len()
        ));
    }
    let mut packed = Vec::with_capacity(row * rows);
    if stride == row {
        packed.extend_from_slice(&pixels[..row * rows]);
    } else {
        for line in pixels.chunks_exact(stride).take(rows) {
            packed.extend_from_slice(&line[..row]);
        }
    }
    if alpha == Alpha::Ignored {
        for px in packed.chunks_exact_mut(4) {
            px[3] = 0xff;
        }
    }
    Ok(packed)
}

/// Hardware keycodes for keysyms, from the display's keymap. GPUI hands us
/// the keysym only; WebKit needs the keycode for `KeyboardEvent.code`.
struct Keycodes {
    keymap: Option<wpe_platform::Keymap>,
    cache: HashMap<u32, u32>,
}

impl Keycodes {
    fn new(display: &wpe_platform::Display) -> Self {
        let keymap = display.keymap();
        if keymap.is_none() {
            log::warn!("webkit engine: display has no keymap; KeyboardEvent.code stays empty");
        }
        Self {
            keymap,
            cache: HashMap::new(),
        }
    }

    fn fill(&mut self, input: PageInput) -> PageInput {
        let PageInput::Key {
            pressed,
            keyval,
            modifiers,
            ..
        } = input
        else {
            return input;
        };
        let keycode = match &self.keymap {
            Some(keymap) => *self
                .cache
                .entry(keyval)
                .or_insert_with(|| keycode_for_keyval(keymap, keyval)),
            None => 0,
        };
        PageInput::Key {
            pressed,
            keyval,
            keycode,
            modifiers,
        }
    }
}

/// The keycode that types `keyval` at the lowest shift level, or 0.
fn keycode_for_keyval(keymap: &wpe_platform::Keymap, keyval: u32) -> u32 {
    use glib::translate::ToGlibPtr as _;
    let mut entries: *mut wpe_platform::ffi::WPEKeymapEntry = std::ptr::null_mut();
    let mut count: u32 = 0;
    // SAFETY: on success the keymap returns a g_malloc'd array of `count`
    // entries that we own and free.
    unsafe {
        let found = wpe_platform::ffi::wpe_keymap_get_entries_for_keyval(
            keymap.to_glib_none().0,
            keyval,
            &mut entries,
            &mut count,
        );
        if found == 0 || entries.is_null() {
            return 0;
        }
        let keycode = std::slice::from_raw_parts(entries, count as usize)
            .iter()
            .min_by_key(|entry| (entry.group, entry.level))
            .map_or(0, |entry| entry.keycode);
        glib::ffi::g_free(entries.cast());
        keycode
    }
}

fn dispatch_input(view: &wpe_platform::View, input: PageInput) {
    use wpe_platform::{Event as WpeEvent, EventType, InputSource, Modifiers};
    let mods = Modifiers::from_bits_truncate;
    let event = match input {
        PageInput::PointerMove { x, y, modifiers } => WpeEvent::pointer_move_new(
            EventType::PointerMove,
            view,
            InputSource::Mouse,
            0,
            mods(modifiers),
            x,
            y,
            0.0,
            0.0,
        ),
        PageInput::PointerLeave => WpeEvent::pointer_move_new(
            EventType::PointerLeave,
            view,
            InputSource::Mouse,
            0,
            mods(0),
            -1.0,
            -1.0,
            0.0,
            0.0,
        ),
        PageInput::PointerButton {
            pressed,
            button,
            x,
            y,
            count,
            modifiers,
        } => WpeEvent::pointer_button_new(
            if pressed {
                EventType::PointerDown
            } else {
                EventType::PointerUp
            },
            view,
            InputSource::Mouse,
            0,
            mods(modifiers),
            button,
            x,
            y,
            // WPE only accepts a press count on button-down events.
            if pressed { count } else { 0 },
        ),
        PageInput::Scroll {
            x,
            y,
            dx,
            dy,
            precise,
            modifiers,
        } => WpeEvent::scroll_new(
            view,
            if precise {
                InputSource::Touchpad
            } else {
                InputSource::Mouse
            },
            0,
            mods(modifiers),
            dx,
            dy,
            precise,
            false,
            x,
            y,
        ),
        PageInput::Key {
            pressed,
            keyval,
            keycode,
            modifiers,
        } => WpeEvent::keyboard_new(
            if pressed {
                EventType::KeyboardKeyDown
            } else {
                EventType::KeyboardKeyUp
            },
            view,
            InputSource::Keyboard,
            0,
            mods(modifiers),
            keycode,
            keyval,
        ),
    };
    view.event(&event);
}

#[cfg(test)]
mod tests {
    use super::{Alpha, DRM_FORMAT_XRGB8888, fourcc_name, pack_rows};

    #[test]
    fn packed_rows_are_copied_unchanged() {
        let pixels: Vec<u8> = (0..16).collect();
        assert_eq!(pack_rows(&pixels, 2, 2, Alpha::Present).unwrap(), pixels);
    }

    #[test]
    fn padded_rows_drop_their_padding() {
        // 1 pixel wide, stride 8: each row has 4 bytes of padding.
        let pixels = [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 0, 0, 0, 0];
        assert_eq!(
            pack_rows(&pixels, 1, 2, Alpha::Present).unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn xrgb_frames_become_opaque() {
        // What WebKit 2.54 sends: XR24 with the padding byte zero.
        let pixels = [238, 238, 238, 0, 10, 20, 30, 0];
        assert_eq!(
            pack_rows(&pixels, 2, 1, Alpha::Ignored).unwrap(),
            [238, 238, 238, 255, 10, 20, 30, 255]
        );
    }

    #[test]
    fn xrgb_fourcc_matches_drm() {
        assert_eq!(DRM_FORMAT_XRGB8888, 0x3432_5258);
        assert_eq!(fourcc_name(DRM_FORMAT_XRGB8888), "XR24");
    }

    #[test]
    fn short_buffers_are_rejected() {
        assert!(pack_rows(&[0; 7], 1, 2, Alpha::Present).is_err());
        assert!(pack_rows(&[], 0, 0, Alpha::Present).is_err());
    }
}
