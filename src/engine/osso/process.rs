//! One Osso engine process. Its page can open windows, and Browser shows each one in a tab.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, Command as Program};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use futures::channel::{mpsc::UnboundedSender, oneshot};
use serde_json::json;

use super::screen::Output;
use super::socket::{Dialog, DialogKind, PageState, Report, Socket, State};
use crate::engine::script_dialog::{Kind, Request};
use crate::engine::{Event, TabId, emit_event, shared_view};

/// The number of the window that every engine has from its start.
pub(super) const FIRST_WINDOW: u32 = 0;
/// The engine cuts long text for the clipboard into parts of one message.
const MAX_PASTE_PART_BYTES: usize = 8 * 1024;

/// The engine program beside this one. Development builds can lack it.
static PROGRAM: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let browser = std::env::current_exe().ok()?;
    let program = browser.with_file_name("osso-engine");
    program.is_file().then_some(program)
});

pub(super) fn is_available() -> bool {
    PROGRAM.is_some()
}

/// Ends the engine when the last of its tabs drops it.
pub(super) struct Process {
    pub socket: Arc<Socket>,
    shared: Arc<Mutex<Shared>>,
}

/// What the thread that listens to the engine shares with the engine thread.
pub(super) struct Shared {
    /// `None` after the end of the last tab. Nothing may touch a surface then.
    pub output: Option<Output>,
    /// The open windows that have a tab.
    pub windows: BTreeMap<u32, WindowTab>,
    pub is_running: bool,
    /// For the next paste that the page asks for.
    pub paste: Option<String>,
    /// The window that the engine shows, of the last report.
    active: u32,
    /// Windows with higher numbers are new.
    newest: u32,
    dialog: Option<Dialog>,
}

pub(super) struct WindowTab {
    pub tab: TabId,
    pub page: PageState,
}

/// Where the listener sends what happens, and the source of numbers for new tabs.
#[derive(Clone)]
pub(super) struct Reports {
    pub events: UnboundedSender<Event>,
    pub inputs: UnboundedSender<crate::engine::EngineInput>,
    pub tab_ids: Arc<AtomicU64>,
}

impl Process {
    pub fn start(
        tab: TabId,
        url: &str,
        output: impl FnOnce(Arc<Socket>) -> Output,
        reports: Reports,
    ) -> Result<Self, String> {
        let (socket, remote) = Socket::pair().map_err(|error| error.to_string())?;
        let child = start_program(remote)?;
        let socket = Arc::new(socket);
        let page = PageState {
            address: url.to_owned(),
            ..PageState::default()
        };
        let shared = Arc::new(Mutex::new(Shared {
            output: Some(output(socket.clone())),
            windows: BTreeMap::from([(FIRST_WINDOW, WindowTab { tab, page })]),
            is_running: true,
            paste: None,
            active: FIRST_WINDOW,
            newest: FIRST_WINDOW,
            dialog: None,
        }));
        let listener = Listener {
            socket: socket.clone(),
            shared: shared.clone(),
            reports,
            copied: String::new(),
        };
        std::thread::Builder::new()
            .name("osso-tab".into())
            .spawn(move || listener.run(child))
            .map_err(|error| format!("start the tab thread: {error}"))?;
        socket.send(&json!({ "open": url }));
        Ok(Self { socket, shared })
    }

    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().expect("osso engine")
    }

    /// The window that waits for this tab.
    pub fn window_of(&self, tab: TabId) -> Option<u32> {
        let shared = self.shared();
        let mut windows = shared.windows.iter();
        windows.find_map(|(window, one)| (one.tab == tab).then_some(*window))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.shared().output = None;
        self.socket.close();
    }
}

fn start_program(socket: OwnedFd) -> Result<Child, String> {
    let program = PROGRAM.as_ref().ok_or("the program is missing")?;
    Program::new(program)
        .arg("embed")
        .stdin(socket)
        .spawn()
        .map_err(|error| format!("start {}: {error}", program.display()))
}

/// Listens to one engine process on a thread of its own.
struct Listener {
    socket: Arc<Socket>,
    shared: Arc<Mutex<Shared>>,
    reports: Reports,
    /// The parts of a copied text that have arrived.
    copied: String,
}

impl Listener {
    fn run(mut self, mut child: Child) {
        let error = loop {
            let received = self.socket.receive().map_err(|error| match error.kind() {
                ErrorKind::UnexpectedEof => "the process has ended".into(),
                _ => error.to_string(),
            });
            if let Err(error) = received.and_then(|(report, file)| self.handle(report, file)) {
                break error;
            }
        };
        self.report_end(&error);
        // It ends without the socket. An engine that hangs must not stay.
        let ended = child.kill().and_then(|()| child.wait());
        if let Err(error) = ended {
            log::error!("osso engine: end: {error}");
        }
    }

    fn report_end(&self, error: &str) {
        let mut shared = self.shared.lock().expect("osso engine");
        shared.is_running = false;
        if shared.output.is_none() {
            return;
        }
        for WindowTab { tab, .. } in shared.windows.values() {
            log::error!("osso engine of tab {tab}: {error}");
            let request = None;
            self.emit(Event::ScriptDialog { tab: *tab, request });
            self.emit(Event::PageStopped { tab: *tab });
        }
    }

    fn emit(&self, event: Event) {
        emit_event(&self.reports.events, event);
    }

    fn handle(&mut self, report: Report, file: Option<File>) -> Result<(), String> {
        let shared = self.shared.clone();
        let mut shared = shared.lock().expect("osso engine");
        let Some(output) = &mut shared.output else {
            return Err("the tab is closed".into());
        };
        match report {
            Report::Memory(size) => {
                output.add_memory(size, &file.ok_or("memory without a file")?)?;
            }
            Report::Picture(memory, picture) => output.show(memory, picture)?,
            Report::State(state) => {
                output.set_painted(state.window);
                self.report_state(&mut shared, state);
            }
            Report::ContextMenu(window) => {
                if let Some(WindowTab { tab, .. }) = shared.windows.get(&window) {
                    self.emit(Event::OssoContextMenu { tab: *tab });
                }
            }
            Report::Copy(part, has_more) => self.copy(&shared, &part, has_more),
            Report::AskPaste => self.paste(shared.paste.take()),
            Report::Failed(reason) => log::info!("osso engine: page not shown: {reason}"),
        }
        Ok(())
    }

    fn copy(&mut self, shared: &Shared, part: &str, has_more: bool) {
        self.copied.push_str(part);
        if has_more {
            return;
        }
        let text = std::mem::take(&mut self.copied);
        if let Some(WindowTab { tab, .. }) = shared.windows.get(&shared.active) {
            self.emit(Event::PageCopiedText { tab: *tab, text });
        }
    }

    fn paste(&self, text: Option<String>) {
        let Some(text) = text else { return };
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (part, next) = rest.split_at(rest.floor_char_boundary(MAX_PASTE_PART_BYTES));
            rest = next;
            self.socket
                .send(&json!({ "paste": [part, !rest.is_empty()] }));
        }
    }

    fn report_state(&self, shared: &mut Shared, state: State) {
        self.report_windows(shared, &state.windows);
        shared.active = state.window;
        // A window that has no tab any more can be active for a moment.
        let Some(shown) = shared.windows.get_mut(&state.window) else {
            return;
        };
        let tab = shown.tab;
        // It has no address before the first page.
        if !state.page.address.is_empty() {
            self.report_page(tab, &state.page, &shown.page);
            shown.page = state.page;
        }
        if state.dialog != shared.dialog {
            let origin = shared_view::origin(&shown.page.address);
            self.report_dialog(tab, origin, state.dialog.clone());
            shared.dialog = state.dialog;
        }
    }

    /// The page opens and closes windows, and the others can change their titles.
    fn report_windows(&self, shared: &mut Shared, listed: &[(u32, String)]) {
        let is_listed = |window: &u32| listed.iter().any(|(number, _)| number == window);
        // The user was in this window.
        let opener = shared.windows.get(&shared.active);
        let opener = opener.or_else(|| shared.windows.values().next());
        let opener = opener.map(|window| window.tab);
        for (window, title) in listed {
            if let Some(opener) = opener.filter(|_| *window > shared.newest) {
                shared.newest = *window;
                self.open_tab(shared, *window, opener);
            }
            if let Some(known) = shared.windows.get_mut(window) {
                self.report_listed_title(known, title);
            }
        }
        shared.windows.retain(|window, closed| {
            if !is_listed(window) {
                self.emit(Event::CloseRequested(closed.tab));
            }
            is_listed(window)
        });
    }

    fn open_tab(&self, shared: &mut Shared, window: u32, opener: TabId) {
        let tab = self.reports.tab_ids.fetch_add(1, Ordering::Relaxed);
        let page = PageState::default();
        shared.windows.insert(window, WindowTab { tab, page });
        self.emit(Event::Opened {
            tab,
            opener,
            background_url: None,
        });
    }

    /// The list has only the beginning of a long title.
    fn report_listed_title(&self, known: &mut WindowTab, title: &str) {
        if title.is_empty() || known.page.title.starts_with(title) {
            return;
        }
        known.page.title = title.to_owned();
        self.emit(Event::Title {
            tab: known.tab,
            title: title.to_owned(),
        });
    }

    fn report_page(&self, tab: TabId, new: &PageState, old: &PageState) {
        if new.address != old.address {
            let uri = new.address.clone();
            self.emit(Event::Uri { tab, uri });
            if self
                .reports
                .inputs
                .unbounded_send(crate::engine::EngineInput::OssoAddress(tab))
                .is_err()
            {
                log::debug!("engine closed before Osso zoom update");
            }
        }
        if let Some(title) = new
            .shown_title()
            .filter(|_| new.shown_title() != old.shown_title())
        {
            let title = title.to_owned();
            self.emit(Event::Title { tab, title });
        }
        if new.is_loading != old.is_loading {
            let loading = new.is_loading;
            self.emit(Event::Loading { tab, loading });
        }
        self.emit(Event::Navigation {
            tab,
            can_back: new.can_go_back,
            can_forward: new.can_go_forward,
        });
    }

    /// Without a dialog, or an origin to name in it, the user sees none.
    fn report_dialog(&self, tab: TabId, origin: Option<String>, dialog: Option<Dialog>) {
        let Some(dialog) = dialog else {
            self.emit(Event::ScriptDialog { tab, request: None });
            return;
        };
        let (reply, answer) = oneshot::channel();
        if let Some(origin) = origin {
            let request = Request {
                origin,
                message: dialog.message,
                kind: match dialog.kind {
                    DialogKind::Alert => Kind::Alert,
                    DialogKind::Confirm => Kind::Confirm,
                    DialogKind::Prompt => Kind::Prompt(dialog.text),
                },
                reply,
            };
            let request = Some(request);
            self.emit(Event::ScriptDialog { tab, request });
        }
        let socket = self.socket.clone();
        let wait = move || {
            // An answer that was dropped cancels.
            let answer = futures::executor::block_on(answer).ok();
            socket.send(&json!({ "close_dialog": answer }));
        };
        let waiting = std::thread::Builder::new().name("osso-dialog".into());
        if let Err(error) = waiting.spawn(wait) {
            log::error!("osso engine of tab {tab}: wait for a dialog: {error}");
            self.socket.send(&json!({ "close_dialog": null }));
        }
    }
}
