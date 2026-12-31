//! Tabs that the user reopened with the experimental Osso engine.
//!
//! Each such tab has its own `osso-engine embed` process with its own empty storage. The windows
//! that its page opens are tabs too, and share the process. The WebKit view is retired as for a
//! sleeping tab, so its session waits in `EngineState::unloaded`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::WindowId;
use serde_json::{Value, json};

use super::tab_unload::UnloadedTab;
use super::windows::WindowLayout;
use super::{Command, EngineState, Event, TabId, emit_event};
use crate::input::PageInput;
use crate::presenter::WaylandObject;
use process::{FIRST_WINDOW, Process, Reports};
use screen::{Output, Screen};

mod process;
mod screen;
mod socket;

/// How far one notch of a mouse wheel scrolls, in CSS pixels.
const WHEEL_STEP: f64 = 60.0;

pub(crate) fn is_available() -> bool {
    process::is_available()
}

#[derive(Default)]
pub(super) struct OssoTabs {
    screen: Option<Screen>,
    tabs: HashMap<TabId, OssoTab>,
}

struct OssoTab {
    engine: Rc<Process>,
    /// The number of the window in the engine.
    window: u32,
    /// The bits of `MouseEvent.buttons`.
    held_buttons: u8,
    zoom: f64,
    held_keys: HashSet<u32>,
}

impl OssoTab {
    fn new(engine: Rc<Process>, window: u32, zoom: f64) -> Self {
        Self {
            engine,
            window,
            zoom,
            held_buttons: 0,
            held_keys: HashSet::new(),
        }
    }

    /// The window that has the pictures of the engine.
    fn shown_window(&self) -> Option<u32> {
        self.engine.shared().output.as_ref().map(Output::window)
    }

    /// The engine obeys for the window that it shows, so this tab can need a moment of that.
    fn send(&self, order: &Value) {
        let shown = self.shown_window().filter(|shown| *shown != self.window);
        if shown.is_some() {
            self.send_show(self.window);
        }
        self.engine.socket.send(order);
        if let Some(shown) = shown {
            self.send_show(shown);
        }
    }

    fn send_show(&self, window: u32) {
        self.engine.socket.send(&json!({ "show_window": window }));
    }

    fn set_visible(&self, is_visible: bool) {
        if let Some(output) = &mut self.engine.shared().output
            && output.window() == self.window
        {
            output.set_visible(is_visible);
        }
    }

    /// Gives this tab the pictures of the engine.
    fn take_pictures(&self, surface: wayland_client::protocol::wl_surface::WlSurface) {
        if let Some(output) = &mut self.engine.shared().output {
            output.retarget(surface, self.window);
        }
        self.send_show(self.window);
    }

    fn resize(&self, layout: &WindowLayout) {
        let (width, height, scale) = layout.page_size();
        self.engine.socket.send(&json!({
            "resize": { "width": f64::from(width) / self.zoom, "height": f64::from(height) / self.zoom, "scale": scale * self.zoom },
        }));
    }

    fn input(&mut self, input: PageInput) {
        let order = match input {
            PageInput::PointerMove { x, y, modifiers } => {
                self.pointer_order(&json!("Move"), (x, y), modifiers)
            }
            PageInput::PointerButton {
                pressed,
                button,
                x,
                y,
                modifiers,
                ..
            } => {
                let Some(action) = self.button_action(button, pressed) else {
                    return;
                };
                self.pointer_order(&action, (x, y), modifiers)
            }
            PageInput::PointerLeave => json!("pointer_left"),
            PageInput::Scroll {
                x,
                y,
                dx,
                dy,
                precise,
                modifiers,
            } => {
                let step = if precise { 1.0 / self.zoom } else { WHEEL_STEP };
                json!({ "wheel": {
                    "x": x / self.zoom, "y": y / self.zoom, "delta_x": -dx * step, "delta_y": -dy * step,
                    "held": self.held_buttons, "modifiers": modifier_names(modifiers),
                } })
            }
            PageInput::Key {
                pressed,
                keyval,
                modifiers,
                ..
            } => self.key_order(keyval, pressed, modifiers),
        };
        self.send(&order);
    }

    fn button_action(&mut self, button: u32, pressed: bool) -> Option<Value> {
        // The number of `MouseEvent.button` and the bit of `MouseEvent.buttons`.
        let (number, bit) = match button {
            1 => (0, 1),
            2 => (1, 4),
            3 => (2, 2),
            _ => return None,
        };
        if pressed {
            self.held_buttons |= bit;
            Some(json!({ "Press": number }))
        } else {
            self.held_buttons &= !bit;
            Some(json!({ "Release": number }))
        }
    }

    fn key_order(&mut self, keyval: u32, pressed: bool, modifiers: u32) -> Value {
        let was_held = if pressed {
            !self.held_keys.insert(keyval)
        } else {
            self.held_keys.remove(&keyval);
            false
        };
        json!({ "key": {
            "is_down": pressed, "is_repeat": was_held, "symbol": keyval,
            "modifiers": modifier_names(modifiers),
        } })
    }

    fn pointer_order(&self, action: &Value, (x, y): (f64, f64), modifiers: u32) -> Value {
        json!({ "pointer": {
            "action": action, "x": x / self.zoom, "y": y / self.zoom,
            "held": self.held_buttons, "modifiers": modifier_names(modifiers),
        } })
    }
}

impl Drop for OssoTab {
    fn drop(&mut self) {
        let mut shared = self.engine.shared();
        let was_open = shared.windows.remove(&self.window).is_some();
        if let Some(output) = &mut shared.output
            && output.window() == self.window
        {
            output.detach();
        }
        drop(shared);
        if !was_open {
            return;
        }
        if self.window == FIRST_WINDOW {
            // The engine keeps this window while it has others. Its page must end.
            self.send(&json!({ "open": "about:blank" }));
        } else {
            self.engine
                .socket
                .send(&json!({ "close_window": self.window }));
        }
    }
}

fn modifier_names(bits: u32) -> Value {
    use crate::input::{MOD_ALT, MOD_CONTROL, MOD_META, MOD_SHIFT};
    json!({
        "control": bits & MOD_CONTROL != 0,
        "shift": bits & MOD_SHIFT != 0,
        "alt": bits & MOD_ALT != 0,
        "meta": bits & MOD_META != 0,
    })
}

impl EngineState {
    /// Replaces the WebKit view of a tab by an Osso engine.
    pub(super) fn open_osso(&mut self, tab: TabId, url: &str) {
        if self.retire_view(tab) {
            self.start_osso(tab, url);
        }
    }

    fn start_osso(&mut self, tab: TabId, url: &str) {
        self.osso.tabs.remove(&tab);
        if let Err(error) = self.try_start_osso(tab, url) {
            log::error!("osso engine of tab {tab}: {error}");
            emit_event(&self.events, Event::PageStopped { tab });
        }
    }

    fn try_start_osso(&mut self, tab: TabId, url: &str) -> Result<(), String> {
        let saved = self.unloaded.get(&tab).ok_or("the tab has no surface")?;
        let screen = match &self.osso.screen {
            Some(screen) => screen.clone(),
            None => {
                let connection = self.presenter.borrow().connection();
                self.osso.screen.insert(Screen::open(connection)?).clone()
            }
        };
        let surface = screen.surface(saved.surface)?;
        let is_visible = self.presenter.borrow().is_shown(saved.surface);
        let output = |socket| Output::new(screen, socket, surface, FIRST_WINDOW, is_visible);
        let reports = Reports {
            events: self.events.clone(),
            tab_ids: self.tab_ids.clone(),
        };
        let engine = Process::start(tab, url, output, reports)?;
        let zoom = self.osso_zoom_store(saved.window).borrow().level(url);
        let osso = OssoTab::new(Rc::new(engine), FIRST_WINDOW, zoom);
        osso.resize(self.windows.entry(saved.window).or_default());
        self.osso.tabs.insert(tab, osso);
        emit_event(&self.events, Event::PageStarted { tab });
        Ok(())
    }

    /// Gives a surface to a window that an Osso page has opened. Tells if the tab is one.
    pub(super) fn attach_osso(
        &mut self,
        window: WindowId,
        tab: TabId,
        surface: WaylandObject,
    ) -> bool {
        let found = self.osso.tabs.iter().find_map(|(opener, osso)| {
            let number = osso.engine.window_of(tab)?;
            Some((
                *opener,
                OssoTab::new(osso.engine.clone(), number, osso.zoom),
            ))
        });
        let Some((opener, osso)) = found else {
            return false;
        };
        let opener = self.unloaded.get(&opener);
        let saved = UnloadedTab::opened(window, surface, opener);
        #[cfg(feature = "containers")]
        emit_event(
            &self.events,
            Event::ContainerChanged {
                tab,
                container: saved.container.clone(),
            },
        );
        self.unloaded.insert(tab, saved);
        self.osso.tabs.insert(tab, osso);
        self.apply_osso_zoom(tab, None);
        true
    }

    pub(super) fn has_osso(&self, tab: TabId) -> bool {
        self.osso.tabs.contains_key(&tab)
    }

    pub(super) fn close_osso(&mut self, tab: TabId) -> bool {
        self.osso.tabs.remove(&tab).is_some()
    }

    pub(super) fn close_all_osso(&mut self) {
        self.osso.tabs.clear();
    }

    pub(super) fn resize_osso(&mut self, window: WindowId) {
        let layout = self.windows.entry(window).or_default();
        for (tab, osso) in &self.osso.tabs {
            let saved = self.unloaded.get(tab);
            let is_inside = saved.is_some_and(|saved| saved.window == window);
            if is_inside && osso.shown_window() == Some(osso.window) {
                osso.resize(layout);
            }
        }
    }

    pub(super) fn show_osso_surface(&mut self, surface: WaylandObject, visible: bool) {
        let mut unloaded = self.unloaded.iter();
        let found = unloaded.find(|(_, saved)| saved.surface.0 == surface.0);
        let Some((tab, window)) = found.map(|(tab, saved)| (*tab, saved.window)) else {
            return;
        };
        let Some(osso) = self.osso.tabs.get(&tab) else {
            return;
        };
        if visible && osso.shown_window() != Some(osso.window) {
            self.retarget_osso(tab, window, surface);
        }
        self.osso.tabs[&tab].set_visible(visible);
    }

    pub(super) fn move_osso_surface(
        &mut self,
        tab: TabId,
        window: WindowId,
        surface: WaylandObject,
    ) {
        // A background sibling gets its new surface when it is shown.
        if let Some(osso) = self.osso.tabs.get(&tab)
            && osso.shown_window() == Some(osso.window)
        {
            self.retarget_osso(tab, window, surface);
        }
    }

    /// The tab gets the pictures of its engine, on this surface.
    fn retarget_osso(&mut self, tab: TabId, window: WindowId, surface: WaylandObject) {
        let (Some(osso), Some(screen)) = (self.osso.tabs.get(&tab), &self.osso.screen) else {
            return;
        };
        match screen.surface(surface) {
            Ok(surface) => osso.take_pictures(surface),
            Err(error) => log::error!("osso engine of tab {tab}: move: {error}"),
        }
        osso.resize(self.windows.entry(window).or_default());
    }

    fn osso_zoom_store(&self, window: WindowId) -> super::sessions::ZoomStore {
        self.sessions
            .zoom_store(self.sessions.private(window).map(|_| window))
    }

    pub(super) fn apply_osso_zoom(&mut self, tab: TabId, factor: Option<f64>) {
        let Some(saved) = self.unloaded.get(&tab) else {
            return;
        };
        let store = self.osso_zoom_store(saved.window);
        let Some(osso) = self.osso.tabs.get_mut(&tab) else {
            return;
        };
        let address = osso
            .engine
            .shared()
            .windows
            .get(&osso.window)
            .map(|w| w.page.address.clone());
        let Some(address) = address else { return };
        let zoom = match factor {
            None => store.borrow().level(&address),
            Some(factor) => {
                let level = super::site_zoom::normalize_level(osso.zoom * factor);
                if let Err(error) = store.borrow_mut().remember(&address, level) {
                    log::error!("Save site zoom: {error:#}");
                }
                level
            }
        };
        if osso.zoom != zoom {
            osso.zoom = zoom;
            if osso.shown_window() == Some(osso.window) {
                osso.resize(self.windows.entry(saved.window).or_default());
            }
        }
    }

    /// Runs a command for an Osso tab. Gives back the commands that are not for one.
    pub(super) fn handle_osso(&mut self, command: Command) -> Option<Command> {
        let tab = match &command {
            Command::Back(tab)
            | Command::Zoom(tab, _)
            | Command::Forward(tab)
            | Command::Reload(tab)
            | Command::ReloadBypassCache(tab)
            | Command::Stop(tab)
            | Command::Print(tab)
            | Command::Load { tab, .. }
            | Command::Input { tab, .. }
            | Command::CopyKey { tab, .. }
            | Command::PasteKey { tab, .. }
            | Command::Focus { tab, .. } => *tab,
            #[cfg(feature = "containers")]
            Command::LoadInContainer { tab, .. } => *tab,
            _ => return Some(command),
        };
        let Some(osso) = self.osso.tabs.get_mut(&tab) else {
            return Some(command);
        };
        match command {
            Command::Zoom(_, factor) => self.apply_osso_zoom(tab, Some(factor)),
            Command::Back(_) => osso.send(&json!({ "go": -1 })),
            Command::Forward(_) => osso.send(&json!({ "go": 1 })),
            Command::Reload(_) | Command::ReloadBypassCache(_) => self.reload_osso(tab),
            Command::Load { url, .. } => self.load_osso(tab, &url),
            #[cfg(feature = "containers")]
            Command::LoadInContainer { url, .. } => self.load_osso(tab, &url),
            Command::PasteKey { input, text, .. } => {
                osso.engine.shared().paste = text;
                osso.input(input);
            }
            Command::Input { input, .. } | Command::CopyKey { input, .. } => osso.input(input),
            Command::Print(_) => {
                let reason = "the Osso engine cannot print yet".into();
                emit_event(&self.events, Event::PrintFailed { tab, reason });
            }
            Command::Focus { focused: false, .. } => osso.held_keys.clear(),
            // The engine cannot stop a load yet, and needs no focus.
            _ => {}
        }
        None
    }

    fn reload_osso(&mut self, tab: TabId) {
        let osso = &self.osso.tabs[&tab];
        let shared = osso.engine.shared();
        let known = shared.windows.get(&osso.window);
        let address = known.map(|window| window.page.address.clone());
        let is_running = shared.is_running;
        drop(shared);
        if is_running {
            osso.send(&json!({ "go": 0 }));
        } else if let Some(address) = address {
            // The user can have typed another one that the engine never reported.
            let uri = address.clone();
            emit_event(&self.events, Event::Uri { tab, uri });
            self.start_osso(tab, &address);
        }
    }

    fn load_osso(&mut self, tab: TabId, url: &str) {
        let osso = &self.osso.tabs[&tab];
        let is_running = osso.engine.shared().is_running;
        if is_running {
            osso.send(&json!({ "open": url }));
        } else {
            self.start_osso(tab, url);
        }
    }
}
