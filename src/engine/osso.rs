//! Tabs that the user reopened with the experimental Osso engine.
//!
//! Each such tab has its own `osso-engine embed` process with its own empty storage. The WebKit
//! view is retired as for a sleeping tab, so its session waits in `EngineState::unloaded`.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::{Child, Command as Program};
use std::sync::{Arc, LazyLock, Mutex};

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::WindowId;
use serde_json::{Value, json};

use super::windows::WindowLayout;
use super::{Command, EngineState, Event, TabId, emit_event};
use crate::input::PageInput;
use crate::presenter::WaylandObject;
use screen::{Output, Screen};
use socket::{Report, Socket, State};

mod screen;
mod socket;

/// How far one notch of a mouse wheel scrolls, in CSS pixels.
const WHEEL_STEP: f64 = 60.0;

/// The engine program beside this one. Development builds can lack it.
static PROGRAM: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let browser = std::env::current_exe().ok()?;
    let program = browser.with_file_name("osso-engine");
    program.is_file().then_some(program)
});

pub(crate) fn is_available() -> bool {
    PROGRAM.is_some()
}

#[derive(Default)]
pub(super) struct OssoTabs {
    screen: Option<Screen>,
    tabs: HashMap<TabId, OssoTab>,
}

struct OssoTab {
    socket: Arc<Socket>,
    shared: Arc<Mutex<Shared>>,
    /// The bits of `MouseEvent.buttons`.
    held_buttons: u8,
    held_keys: HashSet<u32>,
}

/// What the thread that listens to the engine shares with the engine thread.
struct Shared {
    /// `None` after the end of the tab. Nothing may touch the surface then.
    output: Option<Output>,
    state: State,
    is_running: bool,
}

impl OssoTab {
    fn start(
        tab: TabId,
        url: &str,
        output: impl FnOnce(Arc<Socket>) -> Output,
        events: UnboundedSender<Event>,
    ) -> Result<Self, String> {
        let program = PROGRAM.as_ref().ok_or("the program is missing")?;
        let (socket, remote) = Socket::pair().map_err(|error| error.to_string())?;
        let child = Program::new(program)
            .arg("embed")
            .stdin(remote)
            .spawn()
            .map_err(|error| format!("start {}: {error}", program.display()))?;
        let socket = Arc::new(socket);
        let shared = Arc::new(Mutex::new(Shared {
            output: Some(output(socket.clone())),
            state: State {
                address: url.to_owned(),
                ..State::default()
            },
            is_running: true,
        }));
        let listener = Listener {
            tab,
            socket: socket.clone(),
            shared: shared.clone(),
            events,
        };
        std::thread::Builder::new()
            .name("osso-tab".into())
            .spawn(move || listener.run(child))
            .map_err(|error| format!("start the tab thread: {error}"))?;
        socket.send(&json!({ "open": url }));
        Ok(Self {
            socket,
            shared,
            held_buttons: 0,
            held_keys: HashSet::new(),
        })
    }

    fn with_output(&self, change: impl FnOnce(&mut Output)) {
        if let Some(output) = &mut self.shared.lock().expect("osso tab").output {
            change(output);
        }
    }

    fn resize(&self, layout: &WindowLayout) {
        let (width, height, scale) = layout.page_size();
        self.socket.send(&json!({
            "resize": { "width": width, "height": height, "scale": scale },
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
                let step = if precise { 1.0 } else { WHEEL_STEP };
                json!({ "wheel": {
                    "x": x, "y": y, "delta_x": -dx * step, "delta_y": -dy * step,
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
        self.socket.send(&order);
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
            "action": action, "x": x, "y": y,
            "held": self.held_buttons, "modifiers": modifier_names(modifiers),
        } })
    }
}

impl Drop for OssoTab {
    fn drop(&mut self) {
        self.shared.lock().expect("osso tab").output = None;
        self.socket.close();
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

/// Listens to one engine process on a thread of its own.
struct Listener {
    tab: TabId,
    socket: Arc<Socket>,
    shared: Arc<Mutex<Shared>>,
    events: UnboundedSender<Event>,
}

impl Listener {
    fn run(self, mut child: Child) {
        let error = loop {
            let received = self.socket.receive().map_err(|error| match error.kind() {
                ErrorKind::UnexpectedEof => "the process has ended".into(),
                _ => error.to_string(),
            });
            if let Err(error) = received.and_then(|(report, file)| self.handle(report, file)) {
                break error;
            }
        };
        let mut shared = self.shared.lock().expect("osso tab");
        shared.is_running = false;
        if shared.output.is_some() {
            log::error!("osso engine of tab {}: {error}", self.tab);
            emit_event(&self.events, Event::PageStopped { tab: self.tab });
        }
        drop(shared);
        // It ends without the socket. An engine that hangs must not stay.
        let ended = child.kill().and_then(|()| child.wait());
        if let Err(error) = ended {
            log::error!("osso engine of tab {}: end: {error}", self.tab);
        }
    }

    fn handle(&self, report: Report, file: Option<std::fs::File>) -> Result<(), String> {
        let mut shared = self.shared.lock().expect("osso tab");
        let Some(output) = &mut shared.output else {
            return Err("the tab is closed".into());
        };
        match report {
            Report::Memory(size) => {
                output.add_memory(size, &file.ok_or("memory without a file")?)?;
            }
            Report::Picture(memory, picture) => output.show(memory, picture)?,
            // It has no address before the first page.
            Report::State(state) if state.address.is_empty() => {}
            Report::State(state) => {
                self.report_state(&state, &shared.state);
                shared.state = state;
            }
            Report::Failed(reason) => {
                log::info!("osso engine of tab {}: page not shown: {reason}", self.tab);
            }
        }
        Ok(())
    }

    fn report_state(&self, new: &State, old: &State) {
        let tab = self.tab;
        if new.address != old.address {
            let uri = new.address.clone();
            emit_event(&self.events, Event::Uri { tab, uri });
        }
        if let Some(title) = new
            .shown_title()
            .filter(|_| new.shown_title() != old.shown_title())
        {
            let title = title.to_owned();
            emit_event(&self.events, Event::Title { tab, title });
        }
        if new.is_loading != old.is_loading {
            let loading = new.is_loading;
            emit_event(&self.events, Event::Loading { tab, loading });
        }
        let navigation = Event::Navigation {
            tab,
            can_back: new.can_go_back,
            can_forward: new.can_go_forward,
        };
        emit_event(&self.events, navigation);
    }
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
        let output = |socket| Output::new(screen, socket, surface, is_visible);
        let osso = OssoTab::start(tab, url, output, self.events.clone())?;
        osso.resize(self.windows.entry(saved.window).or_default());
        self.osso.tabs.insert(tab, osso);
        emit_event(&self.events, Event::PageStarted { tab });
        Ok(())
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
            if self
                .unloaded
                .get(tab)
                .is_some_and(|saved| saved.window == window)
            {
                osso.resize(layout);
            }
        }
    }

    pub(super) fn show_osso_surface(&self, surface: WaylandObject, visible: bool) {
        let tab = self
            .unloaded
            .iter()
            .find(|(_, saved)| saved.surface.0 == surface.0);
        if let Some(osso) = tab.and_then(|(tab, _)| self.osso.tabs.get(tab)) {
            osso.with_output(|output| output.set_visible(visible));
        }
    }

    /// The tab has moved to the surface of another window.
    pub(super) fn retarget_osso(&mut self, tab: TabId, window: WindowId, surface: WaylandObject) {
        let (Some(osso), Some(screen)) = (self.osso.tabs.get(&tab), &self.osso.screen) else {
            return;
        };
        match screen.surface(surface) {
            Ok(surface) => osso.with_output(|output| output.retarget(surface)),
            Err(error) => log::error!("osso engine of tab {tab}: move: {error}"),
        }
        osso.resize(self.windows.entry(window).or_default());
    }

    /// Runs a command for an Osso tab. Gives back the commands that are not for one.
    pub(super) fn handle_osso(&mut self, command: Command) -> Option<Command> {
        let tab = match &command {
            Command::Back(tab)
            | Command::Forward(tab)
            | Command::Reload(tab)
            | Command::ReloadBypassCache(tab)
            | Command::Stop(tab)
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
            Command::Back(_) => osso.socket.send(&json!({ "go": -1 })),
            Command::Forward(_) => osso.socket.send(&json!({ "go": 1 })),
            Command::Reload(_) | Command::ReloadBypassCache(_) => self.reload_osso(tab),
            Command::Load { url, .. } => self.load_osso(tab, &url),
            #[cfg(feature = "containers")]
            Command::LoadInContainer { url, .. } => self.load_osso(tab, &url),
            Command::Input { input, .. }
            | Command::CopyKey { input, .. }
            | Command::PasteKey { input, .. } => osso.input(input),
            Command::Focus { focused: false, .. } => osso.held_keys.clear(),
            // The engine cannot stop a load yet, and needs no focus.
            _ => {}
        }
        None
    }

    fn reload_osso(&mut self, tab: TabId) {
        let shared = self.osso.tabs[&tab].shared.lock().expect("osso tab");
        let (is_running, address) = (shared.is_running, shared.state.address.clone());
        drop(shared);
        if is_running {
            self.osso.tabs[&tab].socket.send(&json!({ "go": 0 }));
        } else {
            self.start_osso(tab, &address);
        }
    }

    fn load_osso(&mut self, tab: TabId, url: &str) {
        let osso = &self.osso.tabs[&tab];
        let is_running = osso.shared.lock().expect("osso tab").is_running;
        if is_running {
            osso.socket.send(&json!({ "open": url }));
        } else {
            self.start_osso(tab, url);
        }
    }
}
