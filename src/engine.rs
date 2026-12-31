//! WPE WebKit on its own thread.
//!
//! WebKit's UI-process objects live on the thread that first uses them and
//! run from that thread's GLib main loop. This thread owns the default GLib
//! context, every `WebView`, our `WPEDisplay` (`wpe_display.rs`) and the
//! [`Presenter`] that shows each view's frames on its tab's Wayland surface.
//! The GPUI thread talks to it with [`Command`]s and receives [`Event`]s;
//! neither side polls the other.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_void};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::{FutureExt as _, StreamExt as _};
use glib::object::{Cast as _, ObjectExt as _};
use glib::subclass::SignalId;
use gpui_kit::{Bounds, CursorStyle, Pixels, WindowAppearance, WindowId, point, px};
use wpe_platform::{DisplayExt as _, ViewExt as _};
use wpe_webkit::{
    ApplicationInfo, NavigationPolicyDecision, NavigationType, PolicyDecisionExt as _,
    PolicyDecisionType, UserContentFilter, UserContentInjectedFrames, UserContentManager,
    UserScript, UserScriptInjectionTime, WebContext, WebView, WebViewExt as _,
};

pub(crate) mod certificate_exceptions;
mod cli_page;
mod cosmetic;
pub(crate) mod downloads;
mod failed_requests;
mod file_chooser;
mod find;
mod host_root;
mod inline_favicon;
pub(crate) mod media_permission;
pub(crate) mod osso;
mod page_context_menu;
#[cfg(test)]
mod passkey_reply_fixture;
mod redirects;
pub use find::{Find, MAX_COUNTED};
pub use page_context_menu::PageContextMenuRow;
mod print;
#[cfg(feature = "panels")]
pub(crate) mod processes;
pub(crate) mod script_dialog;
#[cfg(feature = "containers")]
mod session_cookies;
mod session_history;
mod session_storage;
mod sessions;
mod shared_view;
pub mod site_connection;
mod site_zoom;
#[cfg(feature = "containers")]
mod tab_containers;
mod tab_media;
mod tab_site_data;
mod tab_unload;
mod tls_error_page;
mod view_zoom;
pub use tab_unload::RestoredView;
use tab_unload::UnloadedTab;
mod windows;

use crate::containers::{ContainerId, Containers};
use crate::enpass;
use crate::input::PageInput;
use crate::presenter::{self, Presenter, WaylandObject};
use crate::wpe_display;
use sessions::Sessions;
#[cfg(feature = "containers")]
use tab_containers::SiteRoute;
use windows::WindowLayout;

pub type TabId = u64;

#[derive(Clone, Debug)]
pub struct InlineLogin {
    document: String,
    pub username_only: bool,
    pub one_time_code: bool,
    pub address_request: Option<String>,
    conditional_id: Option<String>,
}

impl InlineLogin {
    pub fn offers_passkey(&self) -> bool {
        self.conditional_id.is_some()
    }
}

#[derive(Debug)]
pub enum Command {
    #[cfg(feature = "panels")]
    Processes {
        tabs: Vec<processes::Tab>,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
    EnableAgentDialogs(TabId),
    CliPage {
        tab: TabId,
        command: crate::shared_tab::SharedCommand,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
    /// Creates a tab whose frames go to `surface`, a `wl_surface` GPUI keeps
    /// alive until the engine answers [`Event::Closed`].
    Open {
        window: WindowId,
        tab: TabId,
        #[cfg(feature = "containers")]
        container: Option<ContainerId>,
        surface: WaylandObject,
    },
    /// Attaches a page-created tab after the UI creates its Wayland surface.
    Attach {
        window: WindowId,
        tab: TabId,
        surface: WaylandObject,
    },
    Close(TabId),
    Unload(TabId),
    SleepIdleTabs {
        window: WindowId,
        tabs: Vec<TabId>,
        reply: mpsc::Sender<Vec<TabId>>,
    },
    Wake {
        tab: TabId,
        url: Option<String>,
        muted: bool,
        restored: Option<RestoredView>,
    },
    OpenPrivateWindow(WindowId),
    CloseWindow(WindowId, mpsc::Sender<()>),
    MoveTabs {
        destination: WindowId,
        surfaces: Vec<(TabId, WaylandObject)>,
        reply: mpsc::Sender<Result<(), String>>,
    },
    /// Reopens the current URL without moving or renumbering the tab.
    #[cfg(feature = "containers")]
    SetContainer(TabId, Option<ContainerId>),
    #[cfg(feature = "containers")]
    UpdateContainers(Arc<Containers>),
    #[cfg(feature = "containers")]
    LoadInContainer {
        tab: TabId,
        container: Option<ContainerId>,
        url: String,
    },
    SetMediaPaused(TabId, bool),
    Back(TabId),
    Forward(TabId),
    Reload(TabId),
    ReloadBypassCache(TabId),
    Print(TabId),
    Find(TabId, Find),
    Zoom(TabId, f64),
    RestoreOssoZoom(TabId),
    TrustRejectedCertificate {
        tab: TabId,
        uri: String,
        sha256: String,
    },
    ClearSiteCookies {
        window: WindowId,
        container: Option<ContainerId>,
        url: String,
    },
    CopyNavigation {
        from: TabId,
        to: TabId,
        url: String,
        saved_history: Option<String>,
    },
    Stop(TabId),
    QueryLogins {
        tab: TabId,
        query: u64,
        inline: Option<InlineLogin>,
    },
    UsePasskey {
        tab: TabId,
        query: u64,
    },
    FillLogin {
        tab: TabId,
        query: u64,
        selection: crate::browser::NativeLoginSelection,
    },
    CancelLogins {
        tab: TabId,
        query: u64,
    },
    SetMuted {
        tab: TabId,
        muted: bool,
    },
    /// The UI showed or hid a tab surface. A shown surface is committed
    /// again, without a new frame: the UI sends this after creating the
    /// surface's subsurface, and both share one Wayland connection, so the
    /// commit follows it. A hidden surface holds the page's frames.
    SurfaceShown {
        surface: WaylandObject,
        visible: bool,
    },
    /// WebKit Intelligent Tracking Prevention on every session.
    SetTrackingPrevention(bool),
    SetWebsiteAppearance(WindowAppearance),
    #[cfg(any(feature = "bookmarks", feature = "history"))]
    BookmarkIcons(Vec<String>),
    ClearFavicons,
    TabSnapshot {
        tab: TabId,
        request: u64,
        crop: u8,
    },
    WindowPreviews {
        tabs: Vec<TabId>,
        reply: UnboundedSender<(TabId, Vec<u8>)>,
    },
    Load {
        tab: TabId,
        url: String,
    },
    /// Shows the address with the experimental Osso engine until `Wake`.
    OpenOsso {
        tab: TabId,
        url: String,
    },
    /// Maps `tab`'s view and unmaps the previously active one.
    Activate(WindowId, TabId),
    /// The page area, in logical pixels, and the window's scale factor.
    Resize {
        window: WindowId,
        width: u32,
        height: u32,
        scale: f64,
    },
    Input {
        tab: TabId,
        input: PageInput,
    },
    CopyKey {
        tab: TabId,
        input: PageInput,
    },
    PasteKey {
        tab: TabId,
        input: PageInput,
        text: Option<String>,
    },
    ActivatePageContextMenu {
        tab: TabId,
        invocation: u64,
        item: u32,
        paste_text: Option<String>,
    },
    DismissPageContextMenu {
        tab: TabId,
        invocation: u64,
    },
    Focus {
        tab: TabId,
        focused: bool,
    },
}

#[derive(Debug)]
pub enum Event {
    PageStopped {
        tab: TabId,
    },
    PageStarted {
        tab: TabId,
    },
    Loading {
        tab: TabId,
        loading: bool,
    },
    Audio {
        tab: TabId,
        playing: bool,
        muted: bool,
    },
    MediaCapture {
        tab: TabId,
        capturing: bool,
    },
    MediaPlayback {
        tab: TabId,
        requested: bool,
        result: Result<bool, String>,
    },
    Favicon {
        tab: TabId,
        uri: Option<String>,
        png: Option<Arc<Vec<u8>>>,
    },
    #[cfg(any(feature = "bookmarks", feature = "history"))]
    BookmarkIcon {
        url: String,
        png: Arc<Vec<u8>>,
    },
    TabSnapshot {
        tab: TabId,
        request: u64,
        pixels: Option<(Vec<u8>, u32, u32)>,
    },
    Opened {
        tab: TabId,
        opener: TabId,
        background_url: Option<String>,
    },
    /// The page has handled a browser-cli click. Tabs that it opened have
    /// `first_opened` or a later ID, and their `Opened` events come before this one.
    CliClicked {
        tab: TabId,
        first_opened: TabId,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
    #[cfg(feature = "containers")]
    ContainerChanged {
        tab: TabId,
        container: Option<ContainerId>,
    },
    CloseRequested(TabId),
    /// A download of an ordinary tab. It can outlive the tab.
    Download {
        tab: TabId,
        id: u64,
        name: String,
        progress: downloads::Progress,
    },
    /// The first load of the tab became a download, so the tab has no page.
    BlankTabDownloaded(TabId),
    /// The page called `window.print()`.
    PrintRequested(TabId),
    PrintFailed {
        tab: TabId,
        reason: String,
    },
    /// How many times the page has the text that [`Command::Find`] looks for.
    Found {
        tab: TabId,
        matches: u32,
    },
    ControlledViewClosing(TabId),
    SessionHistory {
        tab: TabId,
        url: String,
        history: String,
    },
    /// The `sessionStorage` of the tab as JSON from the engine.
    SessionStorage {
        tab: TabId,
        json: String,
    },
    Navigation {
        tab: TabId,
        can_back: bool,
        can_forward: bool,
    },
    Title {
        tab: TabId,
        title: String,
    },
    Uri {
        tab: TabId,
        uri: String,
    },
    SiteConnection {
        tab: TabId,
        connection: site_connection::SiteConnection,
    },
    Cursor {
        tab: TabId,
        cursor: CursorStyle,
    },
    MediaPermission {
        tab: TabId,
        request: media_permission::Request,
    },
    PasskeyChooser {
        tab: TabId,
        request: Option<crate::security_key::Chooser>,
    },
    /// The provider the user chose holds no passkey for the requesting site.
    PasskeyMissing {
        tab: TabId,
        origin: String,
        provider: enpass::Attachment,
    },
    ScriptDialog {
        tab: TabId,
        request: Option<script_dialog::Request>,
    },
    PageCopiedText {
        tab: TabId,
        text: String,
    },
    PageContextMenu {
        tab: TabId,
        invocation: u64,
        position: Option<(i32, i32)>,
        rows: Vec<PageContextMenuRow>,
    },
    OssoContextMenu {
        tab: TabId,
    },
    OpenInlineLogins {
        tab: TabId,
        target: InlineLogin,
        field_bounds: Bounds<Pixels>,
    },
    LoginEligibility {
        tab: TabId,
        eligible: bool,
    },
    Logins {
        tab: TabId,
        query: u64,
        result: enpass::LoginList,
    },
    LoginFillFinished {
        tab: TabId,
        query: u64,
        outcome: LoginFillOutcome,
    },
    /// The engine no longer touches the tab's surface.
    Closed(TabId),
    /// The engine retired the view but the UI still owns its hidden surface.
    Unloaded(TabId),
    /// The engine could not start or hit an unrecoverable error.
    Failed(String),
}

#[derive(Debug)]
pub enum LoginFillOutcome {
    Filled,
    Denied,
    NoField,
    NoAddress,
    Unavailable,
}

/// Handle to the engine thread. Dropping it stops the thread and waits for
/// it, so no frame reaches a surface after GPUI drops it.
pub struct Engine {
    display: WaylandObject,
    commands: RefCell<Option<UnboundedSender<Command>>>,
    thread: RefCell<Option<std::thread::JoinHandle<()>>>,
    tab_ids: Arc<AtomicU64>,
}

impl Engine {
    /// Starts the engine, presenting on GPUI's Wayland `display`.
    pub fn start(
        containers: Arc<Containers>,
        display: WaylandObject,
    ) -> (Self, UnboundedReceiver<Event>) {
        let (commands, command_rx) = unbounded();
        let (events, event_rx) = unbounded();
        let tab_ids = Arc::new(AtomicU64::new(0));
        let engine_tab_ids = tab_ids.clone();
        let thread = std::thread::Builder::new()
            .name("webkit".into())
            .spawn(move || run_engine(containers, display, command_rx, events, engine_tab_ids))
            .expect("spawn webkit thread");
        let engine = Self {
            display,
            commands: RefCell::new(Some(commands)),
            thread: RefCell::new(Some(thread)),
            tab_ids,
        };
        (engine, event_rx)
    }

    /// Allocates a tab id shared by UI-created and page-created tabs.
    pub fn allocate_tab_id(&self) -> TabId {
        self.tab_ids.fetch_add(1, Ordering::Relaxed)
    }

    pub fn send(&self, command: Command) {
        // The thread only exits once this handle is dropped, or after it has
        // reported `Event::Failed`.
        if let Err(error) = self.try_send(command) {
            log::error!("{error}; command dropped");
        }
    }

    pub(crate) fn try_send(&self, command: Command) -> Result<(), String> {
        let commands = self.commands.borrow();
        let sender = commands.as_ref().ok_or("WebKit engine stopped")?;
        sender
            .unbounded_send(command)
            .map_err(|_| "WebKit engine stopped".into())
    }

    /// Check again when GPUI quits: it can stop before the presenter sees the error.
    pub(crate) fn exit_if_display_failed(&self) {
        // SAFETY: The app calls this from GPUI's quit observer, before GPUI drops the display.
        if let Some(errno) = unsafe { presenter::failure::display_failure_errno(self.display) } {
            presenter::failure::exit_display_failure(errno);
        }
    }

    /// Release WebKit before GPUI drops its display and the process exits.
    pub(crate) fn shutdown(&self) {
        self.commands.borrow_mut().take();
        if let Some(thread) = self.thread.borrow_mut().take()
            && thread.join().is_err()
        {
            log::error!("webkit thread panicked");
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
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
    containers: Arc<Containers>,
    display: WaylandObject,
    commands: UnboundedReceiver<Command>,
    events: UnboundedSender<Event>,
    tab_ids: Arc<AtomicU64>,
) {
    let _reporter = PanicReporter(events.clone());
    let context = glib::MainContext::default();
    let _owner = match context.acquire() {
        Ok(guard) => guard,
        Err(error) => return report_failure(&events, format!("GLib context busy: {error}")),
    };
    let presenter = match start_presenter(&context, display, events.clone()) {
        Ok(presenter) => presenter,
        Err(error) => {
            presenter::log_start_failure(display);
            return report_failure(&events, format!("presenter: {error}"));
        }
    };
    let main_loop = glib::MainLoop::new(Some(&context), false);
    context.spawn_local(run_commands(
        containers,
        presenter,
        events,
        tab_ids,
        commands,
        main_loop.clone(),
    ));
    main_loop.run();
}

/// Creates the presenter for this thread's views and feeds it the
/// compositor's events.
fn start_presenter(
    context: &glib::MainContext,
    display: WaylandObject,
    events: UnboundedSender<Event>,
) -> Result<Rc<RefCell<Presenter>>, String> {
    let (present_tx, mut present_rx) = unbounded();
    let presenter = Rc::new(RefCell::new(Presenter::new(display, present_tx)?));
    presenter::install(presenter.clone());
    let receiver = presenter.clone();
    context.spawn_local(async move {
        while let Some(result) = present_rx.next().await {
            let event = match result {
                Ok(event) => event,
                Err(message) => {
                    let _ = events.unbounded_send(Event::Failed(message));
                    return;
                }
            };
            // Tell WebKit only once the presenter is no longer borrowed.
            let notify = receiver.borrow_mut().handle(event);
            if let Some(notify) = notify {
                notify.send();
            }
        }
    });
    Ok(presenter)
}

/// Runs commands until the `Engine` handle is dropped, then stops the loop.
async fn run_commands(
    containers: Arc<Containers>,
    presenter: Rc<RefCell<Presenter>>,
    events: UnboundedSender<Event>,
    tab_ids: Arc<AtomicU64>,
    mut commands: UnboundedReceiver<Command>,
    main_loop: glib::MainLoop,
) {
    let (view_inputs, mut pending_views) = unbounded();
    let mut state = match EngineState::open(
        containers,
        presenter,
        events.clone(),
        tab_ids,
        view_inputs,
    )
    .await
    {
        Ok(state) => state,
        Err(error) => {
            report_failure(&events, error);
            main_loop.quit();
            return;
        }
    };
    while let Some(input) = next_engine_input(&mut commands, &mut pending_views).await {
        match input {
            #[cfg(feature = "containers")]
            EngineInput::Command(Command::UpdateContainers(config)) => {
                if let Err(error) = state.update_containers(config).await {
                    report_failure(&events, error);
                }
            }
            EngineInput::Command(command) => state.handle(command),
            #[cfg(feature = "containers")]
            EngineInput::SiteRoute(route) => state.route_tab(route),
            EngineInput::CloseControlled(tab) => {
                send_event(&events, Event::ControlledViewClosing(tab));
                state.handle(Command::Close(tab));
            }
        }
    }
    #[cfg(feature = "containers")]
    state.sessions.save_cookies().await;
    state.close_all();
    // WebKit queues page closes on its run loop. Let them run before thread
    // teardown destroys the callbacks under the same lock they can acquire.
    glib::idle_add_local_once(move || main_loop.quit());
}

enum EngineInput {
    Command(Command),
    #[cfg(feature = "containers")]
    SiteRoute(SiteRoute),
    CloseControlled(TabId),
}

async fn next_engine_input(
    commands: &mut UnboundedReceiver<Command>,
    views: &mut UnboundedReceiver<EngineInput>,
) -> Option<EngineInput> {
    futures::select_biased! {
        view = views.next().fuse() => view,
        command = commands.next().fuse() => command.map(EngineInput::Command),
    }
}

fn report_failure(events: &UnboundedSender<Event>, message: String) {
    log::error!("webkit engine: {message}");
    let _ = events.unbounded_send(Event::Failed(message));
}

const ENPASS_WORLD: &str = "enpass";
const ENPASS_HANDLER: &str = "enpass";

// A new-window WebKit configuration can reuse the opener's native content
// controller, even with a distinct UserContentManager property. The relay
// therefore needs a document binding established through the specific view's
// isolated world, rather than trusting which manager emitted the signal.
fn bound_enpass_bridge() -> String {
    let bridge = include_str!("../assets/enpass/bridge.js");
    let prefix = r#""use strict";
{
    // Only the top document is bound to the view. A frame whose ancestors all
    // share its origin uses the top document's relay; other frames get none.
    const root = (() => {
        try {
            let frame = globalThis;
            while (frame !== frame.parent) {
                if (frame.parent.origin !== globalThis.origin) return null;
                frame = frame.parent;
            }
            return frame;
        } catch {
            return null;
        }
    })();
    globalThis.__enpassRoot = root;
    const handler = globalThis.webkit?.messageHandlers?.enpass;
    const binding = globalThis.__enpassReady ??= new Promise(resolve => {
        globalThis.__enpassBind = resolve;
        if (globalThis.__enpassDocument) resolve();
    });
    // A passkey result can take longer than WebKit keeps a script-message
    // reply intact, so the native side acknowledges at once and delivers
    // the result here; a tagged acknowledgement is itself the result.
    const results = new Map();
    globalThis.__enpassReply = (document, id, reply) => {
        if (document === globalThis.__enpassDocument) results.get(id)?.(reply);
    };
    globalThis.__enpassPost = async message => {
        await binding;
        const bound = {...message, document_id: globalThis.__enpassDocument};
        if (message.type !== "passkey") return handler.postMessage(bound);
        const result = new Promise(resolve => results.set(message.id, resolve));
        try {
            const ack = await handler.postMessage(bound);
            return ack?.type === undefined ? await result : ack;
        } finally {
            results.delete(message.id);
        }
    };
    const window = root && {webkit: {messageHandlers: {enpass: {
        postMessage: message => root.__enpassPost(message),
    }}}};
"#;
    format!("{prefix}{bridge}\n}}\n")
}

fn enpass_content_manager() -> UserContentManager {
    let manager = UserContentManager::new();
    shared_view::upload::install(&manager);
    let timing = UserScriptInjectionTime::Start;
    manager.add_script(&UserScript::new(
        include_str!("../assets/enpass/inject.js"),
        UserContentInjectedFrames::AllFrames,
        timing,
        &[],
        &[],
    ));
    manager.add_script(&UserScript::for_world(
        &bound_enpass_bridge(),
        UserContentInjectedFrames::AllFrames,
        timing,
        ENPASS_WORLD,
        &[],
        &[],
    ));
    manager.add_script(&UserScript::for_world(
        concat!(
            include_str!("../assets/enpass/address.js"),
            "\n",
            include_str!("../assets/enpass/inline.js"),
            "\nglobalThis.__enpassFill = ",
            include_str!("../assets/enpass/fill.js"),
        ),
        UserContentInjectedFrames::AllFrames,
        timing,
        ENPASS_WORLD,
        &[],
        &[],
    ));
    manager
}

#[derive(serde::Deserialize)]
struct CssFieldBounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl CssFieldBounds {
    fn visible_bounds(self, zoom: f64, width: i32, height: i32) -> Option<Bounds<Pixels>> {
        let edges = [self.left, self.top, self.right, self.bottom].map(|edge| (edge * zoom) as f32);
        if zoom <= 0.0 || !edges.into_iter().all(f32::is_finite) {
            return None;
        }
        // Clip page-controlled geometry to the native view in logical pixels.
        let [left, top, right, bottom] = edges;
        let bounds = Bounds::from_corners(
            point(px(left.max(0.)), px(top.max(0.))),
            point(px(right.min(width as f32)), px(bottom.min(height as f32))),
        );
        (!bounds.is_empty()).then_some(bounds)
    }
}

#[derive(serde::Deserialize)]
struct BoundPasskeyMessage {
    document_id: String,
    #[serde(flatten)]
    message: PasskeyMessage,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PasskeyMessage {
    AutoFill {
        document_origin: String,
    },
    OpenLogins {
        document_origin: String,
        field_bounds: CssFieldBounds,
        address_request: Option<String>,
        username_only: bool,
        #[serde(default)]
        one_time_code: bool,
        #[serde(default)]
        webauthn: bool,
    },
    /// The frame that opened the inline picker was removed or navigates.
    CancelInlineLogin,
    Capabilities {
        document_origin: String,
    },
    Passkey {
        id: String,
        #[serde(default)]
        conditional: bool,
        page: Box<enpass::PageRequest>,
    },
    Cancel {
        id: String,
    },
}

const MAX_PENDING_PASSKEYS: usize = 2;
static PENDING_PASSKEYS: AtomicUsize = AtomicUsize::new(0);

// Stored with each pending reply, including views that share a content manager.
struct PasskeySlot;

impl PasskeySlot {
    fn acquire() -> Option<Self> {
        PENDING_PASSKEYS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_PENDING_PASSKEYS).then_some(count + 1)
            })
            .ok()?;
        Some(Self)
    }
}

impl Drop for PasskeySlot {
    fn drop(&mut self) {
        PENDING_PASSKEYS.fetch_sub(1, Ordering::Relaxed);
    }
}

type PasskeyResponder = Box<dyn FnOnce(serde_json::Value)>;

struct WaitingPasskey {
    id: String,
    page: enpass::PageRequest,
    respond: PasskeyResponder,
}

struct PendingPasskey {
    id: String,
    task: glib::JoinHandle<()>,
    respond: PasskeyResponder,
    _slot: PasskeySlot,
}

#[derive(Clone, PartialEq, Eq)]
struct LoginBinding {
    origin: String,
    document: String,
}

struct LoginChoices {
    accounts: Vec<enpass::LoginAccount>,
    ticket: Option<enpass::SecretString>,
}

struct LoginOperation {
    query: u64,
    binding: LoginBinding,
    inline: Option<InlineLogin>,
    choices: Option<LoginChoices>,
    task: glib::JoinHandle<()>,
}

impl LoginOperation {
    fn take_selection(
        &mut self,
        query: u64,
        binding: &LoginBinding,
        account_id: &str,
    ) -> Option<(enpass::LoginAccount, Option<enpass::SecretString>)> {
        if self.query != query || &self.binding != binding {
            return None;
        }
        let choices = self.choices.as_ref()?;
        let account = choices
            .accounts
            .iter()
            .find(|a| a.id == account_id)?
            .clone();
        // Clear the entire selection (including the ticket) before starting the fill.
        let choices = self.choices.take()?;
        Some((account, choices.ticket))
    }
}

#[derive(Default)]
struct ViewPasskeys {
    automatic: bool,
    automatic_task: Option<glib::JoinHandle<()>>,
    committed_origin: Option<String>,
    document_id: Option<String>,
    pending: Option<PendingPasskey>,
    conditional: Option<WaitingPasskey>,
    logins: Option<LoginOperation>,
    agent_fill: Option<cli_page::AgentFillOperation>,
}

impl ViewPasskeys {
    fn cancel_logins(&mut self) {
        if let Some(task) = self.automatic_task.take() {
            task.abort();
        }
        if let Some(operation) = self.logins.take() {
            operation.task.abort();
        }
    }

    fn cancel_agent_fill(&mut self) {
        if let Some(operation) = self.agent_fill.take() {
            operation.abort();
        }
    }

    fn cancel(&mut self) {
        if let Some(waiting) = self.conditional.take() {
            (waiting.respond)(serde_json::json!({"type":"cancelled"}));
        }
        if let Some(pending) = self.pending.take() {
            pending.task.abort();
            (pending.respond)(serde_json::json!({"type": "cancelled"}));
        }
    }

    fn invalidate_document(&mut self, router: &PasskeyRouter) {
        if let Some(id) = self.document_id.take() {
            router.borrow_mut().remove(&id);
        }
        self.committed_origin = None;
        self.cancel_logins();
        self.cancel_agent_fill();
        self.cancel();
    }

    fn committed_uri(&self, view: &WebView) -> Option<glib::GString> {
        let uri = view.uri()?;
        in_committed_origin(self.committed_origin.as_deref(), &uri).then_some(uri)
    }

    fn login_binding(&self, view: &WebView) -> Option<LoginBinding> {
        let uri = self.committed_uri(view)?;
        Some(LoginBinding {
            origin: enpass::origin_of(&uri)?,
            document: self.document_id.clone()?,
        })
    }
}

impl Drop for ViewPasskeys {
    fn drop(&mut self) {
        self.cancel_logins();
        self.cancel_agent_fill();
        self.cancel();
    }
}

type ViewPasskeyState = Rc<RefCell<ViewPasskeys>>;
type PasskeyRouter = Rc<RefCell<HashMap<String, BoundPasskeyView>>>;

struct BoundPasskeyView {
    tab: TabId,
    view: glib::WeakRef<WebView>,
    state: std::rc::Weak<RefCell<ViewPasskeys>>,
}

/// True when `uri` is still in the document origin that was committed when
/// the passkey and login state was bound, so it may receive credentials.
fn in_committed_origin(committed: Option<&str>, uri: &str) -> bool {
    enpass::origin_of(uri).is_some_and(|origin| committed == Some(origin.as_str()))
}

fn bind_passkey_document(
    tab: TabId,
    view: &WebView,
    state: &ViewPasskeyState,
    router: &PasskeyRouter,
    origin: Option<String>,
) {
    let id = glib::uuid_string_random().to_string();
    let mut passkeys = state.borrow_mut();
    passkeys.invalidate_document(router);
    passkeys.committed_origin = origin;
    passkeys.document_id = Some(id.clone());
    router.borrow_mut().insert(
        id.clone(),
        BoundPasskeyView {
            tab,
            view: view.downgrade(),
            state: Rc::downgrade(state),
        },
    );
    let id = serde_json::Value::String(id);
    let automatic = passkeys.automatic;
    let desktop = crate::APP_ID == "browser";
    let source = format!(
        "globalThis.__enpassDocument = {id}; globalThis.__enpassAutomatic = {automatic}; globalThis.__enpassDesktop = {desktop}; globalThis.__enpassBind?.(); void 0;"
    );
    view.evaluate_javascript(
        &source,
        Some(ENPASS_WORLD),
        None,
        gio::Cancellable::NONE,
        |result| {
            if let Err(error) = result {
                log::debug!("Enpass document binding: {error}");
            }
        },
    );
}

fn connect_enpass(
    tab: TabId,
    web_view: &WebView,
    router: &PasskeyRouter,
    events: &UnboundedSender<Event>,
    automatic: bool,
) -> ViewPasskeyState {
    let state = ViewPasskeyState::default();
    state.borrow_mut().automatic = automatic;
    let navigation = state.clone();
    let documents = router.clone();
    connect_passkey_messages(web_view, router, events.clone());
    let events = events.clone();
    // Set once a document is displayed. Its login origin is `None` on plain HTTP pages.
    let displayed: RefCell<Option<Option<String>>> = RefCell::default();
    web_view.connect_load_changed(move |view, event| {
        use wpe_webkit::LoadEvent;
        match event {
            LoadEvent::Started => navigation.borrow_mut().invalidate_document(&documents),
            LoadEvent::Committed => {
                let origin = view.uri().as_deref().and_then(enpass::origin_of);
                displayed.replace(Some(origin.clone()));
                bind_passkey_document(tab, view, &navigation, &documents, origin);
            }
            // A download, a 204 or a stopped load ends without a commit and keeps the old document.
            LoadEvent::Finished if navigation.borrow().document_id.is_none() => {
                let Some(origin) = displayed.borrow().clone() else {
                    return;
                };
                bind_passkey_document(tab, view, &navigation, &documents, origin);
            }
            _ => return,
        }
        let eligible = navigation.borrow().committed_origin.is_some();
        send_event(&events, Event::LoginEligibility { tab, eligible });
    });
    state
}

fn connect_passkey_messages(
    web_view: &WebView,
    router: &PasskeyRouter,
    events: UnboundedSender<Event>,
) {
    let manager = web_view
        .user_content_manager()
        .expect("WebView content manager");
    let documents = router.clone();
    manager.connect_script_message_with_reply_received(
        Some(ENPASS_HANDLER),
        move |_, value, reply| {
            let Some(context) = value.context() else {
                reply.return_error_message("Missing JavaScript context");
                return true;
            };
            let original_reply = reply.clone();
            let respond: PasskeyResponder = Box::new(move |payload| {
                // Parse a quoted JSON string in the UI-process JSC context.
                let json_string = serde_json::Value::String(payload.to_string());
                match context.evaluate(&format!("JSON.parse({json_string})")) {
                    Some(value) => original_reply.return_value(&value),
                    None => original_reply.return_error_message("Could not encode Enpass reply"),
                }
            });
            let Some(json) = value.to_json(0) else {
                reply.return_error_message("Invalid Enpass message");
                return true;
            };
            route_passkey_message(&documents, &json, respond, &events);
            true
        },
    );
    if !manager.register_script_message_handler_with_reply(ENPASS_HANDLER, Some(ENPASS_WORLD)) {
        log::error!("could not register isolated Enpass message handler");
    }
}

fn route_passkey_message(
    router: &PasskeyRouter,
    json: &str,
    respond: PasskeyResponder,
    events: &UnboundedSender<Event>,
) {
    if !enpass::page_message_within_bounds(json) {
        respond(serde_json::json!({"type": "not_allowed"}));
        return;
    }
    let Ok(message) = serde_json::from_str::<BoundPasskeyMessage>(json) else {
        respond(serde_json::json!({"type": "not_allowed"}));
        return;
    };
    let binding = router
        .borrow()
        .get(&message.document_id)
        .and_then(|binding| {
            Some((
                binding.tab,
                binding.view.upgrade()?,
                binding.state.upgrade()?,
            ))
        });
    let Some((tab, view, state)) = binding else {
        respond(serde_json::json!({"type": "cancelled"}));
        return;
    };
    match message.message {
        PasskeyMessage::AutoFill { document_origin } => {
            start_automatic_fill(&state, &view, &document_origin);
            respond(serde_json::json!({}));
        }
        PasskeyMessage::Capabilities { document_origin } => {
            let eligible = matches_document(&state, &view, &document_origin);
            glib::MainContext::default().spawn_local(async move {
                let platform = eligible && enpass::platform_available().await;
                respond(serde_json::json!({"type":"capabilities", "platform":platform}));
            });
        }
        PasskeyMessage::OpenLogins {
            document_origin,
            field_bounds,
            username_only,
            one_time_code,
            address_request,
            webauthn,
        } => {
            if !matches_document(&state, &view, &document_origin)
                || ((address_request.is_some() || one_time_code) && crate::APP_ID != "browser")
                || (one_time_code && (username_only || address_request.is_some() || webauthn))
            {
                respond(serde_json::json!({"type":"not_allowed"}));
                return;
            }
            let Some(field_bounds) = view.wpe_view().and_then(|page| {
                field_bounds.visible_bounds(view.zoom_level(), page.width(), page.height())
            }) else {
                respond(serde_json::json!({"type":"not_allowed"}));
                return;
            };
            let conditional_id = state
                .borrow()
                .conditional
                .as_ref()
                .filter(|_| webauthn)
                .map(|request| request.id.clone());
            let target = InlineLogin {
                document: message.document_id,
                address_request,
                username_only,
                one_time_code,
                conditional_id,
            };
            send_event(
                events,
                Event::OpenInlineLogins {
                    tab,
                    target,
                    field_bounds,
                },
            );
            respond(serde_json::json!({}));
        }
        PasskeyMessage::CancelInlineLogin => {
            let mut state = state.borrow_mut();
            if state.logins.as_ref().is_some_and(|op| op.inline.is_some()) {
                state.cancel_logins();
                // The document stays eligible; this event closes its open picker.
                let eligible = true;
                send_event(events, Event::LoginEligibility { tab, eligible });
            }
            respond(serde_json::json!({}));
        }
        PasskeyMessage::Passkey {
            id,
            page,
            conditional,
        } => {
            respond(serde_json::json!({}));
            let request = WaitingPasskey {
                respond: deliver_passkey_result(&view, message.document_id, &id),
                id,
                page: *page,
            };
            if conditional {
                state.borrow_mut().defer_passkey(request, &view);
            } else {
                start_passkey_request(tab, &state, &view, request, events);
            }
        }
        PasskeyMessage::Cancel { id } => {
            let mut state = state.borrow_mut();
            if state
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == id)
                || state
                    .conditional
                    .as_ref()
                    .is_some_and(|waiting| waiting.id == id)
            {
                state.cancel();
            }
            respond(serde_json::json!({}));
        }
    }
}

/// WebKit extracts a script-message reply with its shared deserialization
/// context, which it replaces after 10 s idle; a reply object built in the
/// old context then reaches the page empty. Passkey results can wait on the
/// user for longer, so they go to the document's isolated-world bridge.
fn deliver_passkey_result(view: &WebView, document: String, id: &str) -> PasskeyResponder {
    let view = view.downgrade();
    let target = format!(
        "{}, {}",
        serde_json::Value::String(document),
        serde_json::Value::String(id.to_owned())
    );
    Box::new(move |result| {
        let Some(view) = view.upgrade() else { return };
        let source = format!("globalThis.__enpassReply?.({target}, {result}); void 0;");
        view.evaluate_javascript(
            &source,
            Some(ENPASS_WORLD),
            None,
            gio::Cancellable::NONE,
            |outcome| {
                if let Err(error) = outcome {
                    log::warn!("Enpass passkey result delivery: {error}");
                }
            },
        );
    })
}

fn matches_document(state: &ViewPasskeyState, view: &WebView, origin: &str) -> bool {
    state
        .borrow()
        .committed_uri(view)
        .and_then(|uri| enpass::origin_of(&uri))
        .as_deref()
        == Some(origin)
}

impl ViewPasskeys {
    fn defer_passkey(&mut self, waiting: WaitingPasskey, view: &WebView) {
        let origin = self
            .committed_uri(view)
            .and_then(|uri| enpass::origin_of(&uri));
        if self.pending.is_some()
            || self.conditional.is_some()
            || self.agent_fill.is_some()
            || !matches!(waiting.page.ceremony, enpass::Ceremony::Get { .. })
            || origin.as_deref() != Some(&waiting.page.document_origin)
        {
            let subject = passkey_subject(&waiting.page);
            refuse_passkey(
                waiting.respond,
                &subject,
                "conditional request while busy or invalid",
            );
            return;
        }
        self.conditional = Some(waiting);
    }

    fn take_conditional(&mut self, query: u64, binding: &LoginBinding) -> Option<WaitingPasskey> {
        let login = self.logins.as_ref()?;
        let id = login.inline.as_ref()?.conditional_id.as_ref()?;
        if login.query != query || &login.binding != binding || &self.conditional.as_ref()?.id != id
        {
            return None;
        }
        self.conditional.take()
    }
}

/// Names the request in the log. Private tabs have no passkey bridge.
fn passkey_subject(page: &enpass::PageRequest) -> String {
    let app_id = if page.app_id.is_some() {
        "with"
    } else {
        "without"
    };
    format!(
        "{:?} (RP ID {:?}, {app_id} AppID, user verification {:?})",
        page.document_origin,
        page.rp_id.as_deref().unwrap_or_default(),
        page.user_verification
    )
}

fn refuse_passkey(respond: PasskeyResponder, subject: &str, reason: &str) {
    log::warn!("passkey request from {subject} not allowed: {reason}");
    respond(serde_json::json!({"type": "not_allowed"}));
}

fn log_passkey_result(
    subject: &str,
    result: &anyhow::Result<(enpass::Reply, Option<enpass::Attachment>)>,
) {
    let (reply, provider) = match result {
        Ok(result) => result,
        Err(error) => {
            log::warn!("passkey request from {subject}: {error:#}");
            return;
        }
    };
    let provider = provider
        .as_ref()
        .map_or("no provider", enpass::Attachment::label);
    let outcome = reply.outcome();
    log::info!("passkey request from {subject}, {provider}: {outcome}");
}

fn start_passkey_request(
    tab: TabId,
    state: &ViewPasskeyState,
    view: &WebView,
    waiting: WaitingPasskey,
    events: &UnboundedSender<Event>,
) {
    let WaitingPasskey { id, page, respond } = waiting;
    let subject = passkey_subject(&page);
    let mut passkeys = state.borrow_mut();
    if passkeys.pending.is_some() || passkeys.conditional.is_some() || passkeys.agent_fill.is_some()
    {
        refuse_passkey(respond, &subject, "another request is pending");
        return;
    }
    let Some(uri) = passkeys.committed_uri(view) else {
        refuse_passkey(respond, &subject, "no committed document");
        return;
    };
    let (request, client_data) = match enpass::Request::from_page(id.clone(), &uri, page) {
        Ok(request) => request,
        Err(error) => {
            refuse_passkey(respond, &subject, &error.to_string());
            return;
        }
    };
    let Some(slot) = PasskeySlot::acquire() else {
        refuse_passkey(respond, &subject, "too many pending requests");
        return;
    };
    let weak_state = Rc::downgrade(state);
    let events = events.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        let result = crate::security_key::request_passkey(tab, &events, &request).await;
        log_passkey_result(&subject, &result);
        if let Ok((enpass::Reply::NoCredential, Some(provider))) = &result {
            emit_event(
                &events,
                Event::PasskeyMissing {
                    tab,
                    origin: request.origin,
                    provider: *provider,
                },
            );
        }
        if let Some(state) = weak_state.upgrade() {
            let pending = state.borrow_mut().pending.take();
            if let Some(pending) = pending {
                (pending.respond)(passkey_reply(result, &client_data));
            }
        }
    });
    passkeys.pending = Some(PendingPasskey {
        id,
        task,
        respond,
        _slot: slot,
    });
}

fn passkey_reply(
    result: anyhow::Result<(enpass::Reply, Option<enpass::Attachment>)>,
    client_data: &str,
) -> serde_json::Value {
    let Ok((reply, attachment)) = result else {
        return serde_json::json!({"type":"error"});
    };
    let mut value = serde_json::json!(reply);
    if matches!(
        reply,
        enpass::Reply::Assertion { .. } | enpass::Reply::Attestation { .. }
    ) {
        value["client_data_json"] = URL_SAFE_NO_PAD.encode(client_data).into();
        value["authenticator_attachment"] = serde_json::json!(attachment);
    }
    if matches!(reply, enpass::Reply::Attestation { .. })
        && attachment == Some(enpass::Attachment::Platform)
    {
        value["resident_key"] = true.into();
    }
    value
}

async fn request_address_fill(
    view: glib::WeakRef<WebView>,
    binding: LoginBinding,
    request: String,
) -> LoginFillOutcome {
    use enpass::AddressReply;
    let address = match enpass::request_address(&binding.origin, &binding.document).await {
        Ok(Some(AddressReply::Address(address))) => address,
        Ok(Some(AddressReply::Denied)) => return LoginFillOutcome::Denied,
        Ok(Some(AddressReply::NoCredential)) => return LoginFillOutcome::NoAddress,
        Ok(Some(AddressReply::Error) | None) | Err(_) => return LoginFillOutcome::Unavailable,
    };
    let Some(view) = view.upgrade() else {
        return LoginFillOutcome::Unavailable;
    };
    let json = serde_json::to_string(&address).expect("address contains only strings");
    if evaluate_address_fill(&view, &binding, &request, &json).await {
        LoginFillOutcome::Filled
    } else {
        LoginFillOutcome::NoField
    }
}

async fn evaluate_address_fill(
    view: &WebView,
    binding: &LoginBinding,
    request: &str,
    address: &str,
) -> bool {
    let args = glib::VariantDict::new(None);
    args.insert("origin", binding.origin.as_str());
    args.insert("documentId", binding.document.as_str());
    args.insert("request", request);
    args.insert("address", address);
    let body = r#"
        const target = globalThis.__enpassFillAddress;
        if (self.origin !== origin || globalThis.__enpassDocument !== documentId || target?.request !== request) return false;
        delete globalThis.__enpassFillAddress;
        return target.fill(JSON.parse(address));
    "#;
    view.call_async_javascript_function_future(body, Some(&args.end()), Some(ENPASS_WORLD), None)
        .await
        .is_ok_and(|value| value.to_boolean())
}

fn start_automatic_fill(state: &ViewPasskeyState, view: &WebView, origin: &str) {
    let mut state = state.borrow_mut();
    if !state.automatic || state.automatic_task.is_some() || state.logins.is_some() {
        return;
    }
    let Some(binding) = state.login_binding(view).filter(|b| b.origin == origin) else {
        return;
    };
    let view = view.downgrade();
    state.automatic_task = Some(glib::MainContext::default().spawn_local(async move {
        let LoginBinding { origin, document } = binding;
        let reply = enpass::request_automatic_fill(&origin, &document).await;
        let credentials = match reply {
            Ok(Some(enpass::PasswordReply::Password(login))) => login,
            Ok(_) => return,
            Err(error) => return log::warn!("Enpass automatic login: {error:#}"),
        };
        let Some(view) = view.upgrade() else { return };
        if in_committed_origin(Some(&origin), view.uri().as_deref().unwrap_or_default()) {
            evaluate_login_fill(
                &view,
                &origin,
                &document,
                credentials.into_json_argument(),
                FillTarget::Automatic,
            )
            .await;
        }
    }));
}

#[derive(Clone, Copy, PartialEq)]
enum FillTarget {
    Toolbar,
    Inline,
    Username,
    Code,
    Automatic,
}

impl FillTarget {
    fn selected(inline: Option<&InlineLogin>) -> Self {
        match inline {
            None => Self::Toolbar,
            Some(field) if field.one_time_code => Self::Code,
            Some(field) if field.username_only => Self::Username,
            Some(_) => Self::Inline,
        }
    }
}

// An inline fill runs in the frame whose field opened the picker.
const LOGIN_FILL_BODY: &str = r#"
    const code = inline === "code";
    const fill = code || inline === "inline" ? globalThis.__enpassInlineFill : globalThis.__enpassFill;
    return fill?.(origin, documentId, ...JSON.parse(login), inline, null, false, code) ?? false;
"#;

async fn query_login_choices(
    binding: &LoginBinding,
    target: FillTarget,
) -> Result<LoginChoices, enpass::LoginList> {
    if target == FillTarget::Username {
        return match enpass::query_logins(&binding.origin).await {
            enpass::LoginList::Accounts(accounts) => Ok(LoginChoices {
                accounts,
                ticket: None,
            }),
            other => Err(other),
        };
    }
    match enpass::query_picker_logins(&binding.origin, &binding.document).await {
        Ok(Some(enpass::PickerLoginsReply::PickerLogins {
            mut accounts,
            ticket,
        })) => {
            if target == FillTarget::Code {
                accounts.retain(|account| account.has_code);
            }
            Ok(LoginChoices {
                accounts,
                ticket: Some(ticket),
            })
        }
        Ok(Some(enpass::PickerLoginsReply::Locked)) => Err(enpass::LoginList::Locked),
        Ok(Some(enpass::PickerLoginsReply::Error)) => Err(enpass::LoginList::LoadFailed),
        Ok(None) => Err(enpass::LoginList::CannotConnect),
        Err(error) => {
            log::warn!("Enpass picker query: {error:#}");
            Err(enpass::LoginList::LoadFailed)
        }
    }
}

fn spawn_login_query(
    state: &ViewPasskeyState,
    binding: LoginBinding,
    tab: TabId,
    query: u64,
    target: FillTarget,
    events: UnboundedSender<Event>,
) -> glib::JoinHandle<()> {
    let state = Rc::downgrade(state);
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = query_login_choices(&binding, target).await;
        let Some(state) = state.upgrade() else { return };
        let mut state = state.borrow_mut();
        let Some(operation) = state
            .logins
            .as_mut()
            .filter(|op| op.query == query && op.binding == binding)
        else {
            return;
        };
        let result = match result {
            Ok(choices) => {
                let accounts = choices.accounts.clone();
                operation.choices = Some(choices);
                enpass::LoginList::Accounts(accounts)
            }
            Err(result) => result,
        };
        send_event(&events, Event::Logins { tab, query, result });
    })
}

async fn fill_selected_login(
    view: glib::WeakRef<WebView>,
    binding: LoginBinding,
    account: enpass::LoginAccount,
    ticket: Option<enpass::SecretString>,
    target: FillTarget,
) -> LoginFillOutcome {
    if target == FillTarget::Username || (target != FillTarget::Code && !account.has_password) {
        let Some(view) = view.upgrade() else {
            return LoginFillOutcome::Unavailable;
        };
        return evaluate_login_fill(
            &view,
            &binding.origin,
            &binding.document,
            account.username_argument(),
            target,
        )
        .await;
    }
    let Some(ticket) = ticket else {
        return LoginFillOutcome::Unavailable;
    };
    request_login_fill(view, binding, ticket, account.id, target).await
}

async fn request_login_fill(
    view: glib::WeakRef<WebView>,
    binding: LoginBinding,
    ticket: enpass::SecretString,
    id: String,
    target: FillTarget,
) -> LoginFillOutcome {
    let LoginBinding {
        origin,
        document: document_id,
    } = binding;
    let code = target == FillTarget::Code;
    let reply = enpass::request_picker_fill(&origin, &document_id, ticket, &id, code).await;
    let argument = match reply {
        Ok(Some(enpass::PasswordReply::Password(credentials))) if !code => {
            credentials.into_json_argument()
        }
        Ok(Some(enpass::PasswordReply::Code { code: digits })) if code => {
            let Some(argument) = digits.into_code_argument() else {
                return LoginFillOutcome::Unavailable;
            };
            argument
        }
        Ok(Some(enpass::PasswordReply::Denied(_))) => return LoginFillOutcome::Denied,
        Ok(_) => return LoginFillOutcome::Unavailable,
        Err(_) => {
            log::warn!("Enpass picker fill failed");
            return LoginFillOutcome::Unavailable;
        }
    };
    let Some(view) = view.upgrade() else {
        return LoginFillOutcome::Unavailable;
    };
    let current_origin = view.uri().as_deref().and_then(enpass::origin_of);
    if current_origin.as_ref() != Some(&origin) {
        return LoginFillOutcome::Unavailable;
    }
    evaluate_login_fill(&view, &origin, &document_id, argument, target).await
}

async fn evaluate_login_fill(
    view: &WebView,
    origin: &str,
    document_id: &str,
    login: enpass::SecretString,
    target: FillTarget,
) -> LoginFillOutcome {
    let evaluation = {
        let args = glib::VariantDict::new(None);
        args.insert("origin", origin);
        args.insert("documentId", document_id);
        let mode = match target {
            FillTarget::Toolbar => "",
            FillTarget::Inline | FillTarget::Username => "inline",
            FillTarget::Code => "code",
            FillTarget::Automatic => "automatic",
        };
        args.insert("inline", mode);
        args.insert("login", login.as_str());
        view.call_async_javascript_function_future(
            LOGIN_FILL_BODY,
            Some(&args.end()),
            Some(ENPASS_WORLD),
            None,
        )
    };
    match evaluation.await {
        Ok(value) if value.to_boolean() => LoginFillOutcome::Filled,
        Ok(_) => LoginFillOutcome::NoField,
        Err(_) => {
            log::debug!("Enpass fill script failed");
            LoginFillOutcome::Unavailable
        }
    }
}

struct EngineTab {
    #[cfg(feature = "containers")]
    container: Option<ContainerId>,
    window: Option<WindowId>,
    #[cfg(feature = "containers")]
    route_after_attach: Option<SiteRoute>,
    zoom: view_zoom::ViewZoom,
    web_view: WebView,
    session_storage: session_storage::SessionStorage,
    view: wpe_platform::View,
    surface: Option<WaylandObject>,
    close_handler: glib::SignalHandlerId,
    connection_signals: site_connection::ConnectionSignals,
    page_context_menu: page_context_menu::PageContextMenu,
    open_hooks: OpenHooks,
    dialogs: Option<Rc<script_dialog::Dialogs>>,
    failed_requests: failed_requests::FailedRequests,
    /// Only for a tab that browser-cli can drive.
    downloads: Option<downloads::Downloads>,
    cli_pointer: shared_view::page_input::PointerPlace,
    passkeys: ViewPasskeyState,
    passkey_router: PasskeyRouter,
    /// browser-cli drives this tab while another tab is shown, so its view
    /// stays mapped: the page runs as a visible page, with animation frames,
    /// observers and timers, but its frames are held until it is shown.
    renders_in_background: bool,
}

impl EngineTab {
    fn query_logins(
        &self,
        tab: TabId,
        query: u64,
        inline: Option<InlineLogin>,
        events: UnboundedSender<Event>,
    ) {
        let mut state = self.passkeys.borrow_mut();
        state.cancel_logins();
        let binding = state.login_binding(&self.web_view).filter(|binding| {
            state.agent_fill.is_none()
                && inline
                    .as_ref()
                    .is_none_or(|target| target.document == binding.document)
        });
        let Some(binding) = binding else {
            send_event(
                &events,
                Event::Logins {
                    tab,
                    query,
                    result: enpass::LoginList::LoadFailed,
                },
            );
            return;
        };
        let target = FillTarget::selected(inline.as_ref());
        let task = if let Some(request) = inline
            .as_ref()
            .and_then(|target| target.address_request.clone())
        {
            let fill = request_address_fill(self.web_view.downgrade(), binding.clone(), request);
            glib::MainContext::ref_thread_default().spawn_local(async move {
                let outcome = fill.await;
                send_event(
                    &events,
                    Event::LoginFillFinished {
                        tab,
                        query,
                        outcome,
                    },
                );
            })
        } else {
            spawn_login_query(&self.passkeys, binding.clone(), tab, query, target, events)
        };
        state.logins = Some(LoginOperation {
            query,
            binding,
            inline,
            choices: None,
            task,
        });
    }

    fn fill_login(
        &self,
        tab: TabId,
        query: u64,
        selection: crate::browser::NativeLoginSelection,
        events: UnboundedSender<Event>,
    ) {
        let mut state = self.passkeys.borrow_mut();
        let Some(binding) = state.login_binding(&self.web_view) else {
            return;
        };
        let Some(operation) = state.logins.as_mut() else {
            return;
        };
        let Some((account, ticket)) =
            operation.take_selection(query, &binding, selection.account_id())
        else {
            return;
        };
        operation.task.abort();
        let view = self.web_view.downgrade();
        let target = FillTarget::selected(operation.inline.as_ref());
        operation.task = glib::MainContext::ref_thread_default().spawn_local(async move {
            let outcome = fill_selected_login(view, binding, account, ticket, target).await;
            send_event(
                &events,
                Event::LoginFillFinished {
                    tab,
                    query,
                    outcome,
                },
            );
        });
    }

    fn use_passkey(&self, tab: TabId, query: u64, events: &UnboundedSender<Event>) {
        let mut state = self.passkeys.borrow_mut();
        let Some(binding) = state.login_binding(&self.web_view) else {
            return;
        };
        let Some(waiting) = state.take_conditional(query, &binding) else {
            return;
        };
        state.cancel_logins();
        drop(state);
        start_passkey_request(tab, &self.passkeys, &self.web_view, waiting, events);
    }

    fn cancel_logins(&self, query: u64) {
        let mut state = self.passkeys.borrow_mut();
        if state.logins.as_ref().is_some_and(|op| op.query == query) {
            state.cancel_logins();
        }
    }

    fn close(self) {
        // try_close emits the same signal as window.close(). This view is
        // already retired, so it must not request another tab-level close.
        self.passkeys
            .borrow_mut()
            .invalidate_document(&self.passkey_router);
        if let Some(dialogs) = self.dialogs {
            dialogs.cancel();
        }
        self.web_view.disconnect(self.close_handler);
        self.connection_signals.disconnect(&self.web_view);
        self.web_view.try_close();
    }
}

struct EngineState {
    display: wpe_platform::Display,
    web_context: WebContext,
    presenter: Rc<RefCell<Presenter>>,
    keycodes: Keycodes,
    sessions: Sessions,
    #[cfg(feature = "containers")]
    containers: Rc<RefCell<Arc<Containers>>>,
    view_inputs: UnboundedSender<EngineInput>,
    tabs: HashMap<TabId, EngineTab>,
    unloaded: HashMap<TabId, UnloadedTab>,
    osso: osso::OssoTabs,
    windows: HashMap<WindowId, WindowLayout>,
    events: UnboundedSender<Event>,
    tab_ids: Arc<AtomicU64>,
    pending: Rc<RefCell<HashMap<TabId, EngineTab>>>,
    passkey_router: PasskeyRouter,
    automation: bool,
    automation_opener: Rc<std::cell::Cell<Option<TabId>>>,
    automation_waiting: Rc<RefCell<Vec<TabId>>>,
    /// Tabs with an open print dialog, or a page that is being drawn.
    printing: Rc<RefCell<HashSet<TabId>>>,
    paste_clipboard: Option<wpe_display::PasteClipboard>,
    copy_clipboard: Option<wpe_display::CopyClipboard>,
}

#[derive(Clone)]
struct AutomationHooks {
    cosmetic: UserContentFilter,
    context: WebContext,
    display: wpe_platform::Display,
    pending: Rc<RefCell<HashMap<TabId, EngineTab>>>,
    presenter: Rc<RefCell<Presenter>>,
    events: UnboundedSender<Event>,
    tab_ids: Arc<AtomicU64>,
    passkey_router: PasskeyRouter,
    #[cfg(feature = "containers")]
    containers: Rc<RefCell<Arc<Containers>>>,
    view_inputs: UnboundedSender<EngineInput>,
    opener: Rc<std::cell::Cell<Option<TabId>>>,
    waiting: Rc<RefCell<Vec<TabId>>>,
}

impl AutomationHooks {
    fn from_state(state: &EngineState) -> Self {
        Self {
            cosmetic: state.sessions.cosmetic.clone(),
            context: state.web_context.clone(),
            display: state.display.clone(),
            pending: state.pending.clone(),
            presenter: state.presenter.clone(),
            events: state.events.clone(),
            tab_ids: state.tab_ids.clone(),
            passkey_router: state.passkey_router.clone(),
            #[cfg(feature = "containers")]
            containers: state.containers.clone(),
            view_inputs: state.view_inputs.clone(),
            opener: state.automation_opener.clone(),
            waiting: state.automation_waiting.clone(),
        }
    }

    fn create_web_view(&self) -> WebView {
        let network = self
            .context
            .network_session_for_automation()
            .expect("automation network session is available");
        let manager = session_content_manager(true, &self.cosmetic);
        let web_view = WebView::builder()
            .display(&self.display)
            .web_context(&self.context)
            .network_session(&network)
            .user_content_manager(&manager)
            .is_controlled_by_automation(true)
            .build();
        self.register_web_view(&web_view);
        web_view
    }

    fn register_web_view(&self, web_view: &WebView) {
        let tab = self.tab_ids.fetch_add(1, Ordering::Relaxed);
        let hooks = OpenHooks {
            cosmetic: self.cosmetic.clone(),
            zoom: Rc::new(RefCell::new(site_zoom::SiteZoom::temporary())),
            #[cfg(feature = "containers")]
            container: None,
            private_window: None,
            #[cfg(feature = "containers")]
            containers: self.containers.clone(),
            view_inputs: self.view_inputs.clone(),
            events: self.events.clone(),
            tab_ids: self.tab_ids.clone(),
            pending: self.pending.clone(),
            presenter: self.presenter.clone(),
            passkey_router: self.passkey_router.clone(),
            automation: true,
        };
        if let Err(error) = hooks.register_pending_tab(tab, web_view) {
            report_failure(&self.events, format!("automation tab {tab}: {error}"));
            return;
        }
        self.publish_tab(tab);
    }

    fn publish_tab(&self, tab: TabId) {
        let Some(opener) = self.opener.get() else {
            self.waiting.borrow_mut().push(tab);
            return;
        };
        send_event(
            &self.events,
            Event::Opened {
                tab,
                opener,
                background_url: None,
            },
        );
    }
}

struct AutomationStartup {
    ready: glib::MainLoop,
    hooks: std::cell::OnceCell<AutomationHooks>,
}

impl AutomationStartup {
    fn listen(context: &WebContext) -> Rc<Self> {
        let startup = Rc::new(Self {
            ready: glib::MainLoop::new(None, false),
            hooks: std::cell::OnceCell::new(),
        });
        let pending = startup.clone();
        context.connect_automation_started(move |_, session| {
            session.set_application_info(&automation_application_info());
            // WebKit expects the create-view handler when this signal returns.
            // Dispatch the filter-store callbacks if the driver arrived first.
            if pending.hooks.get().is_none() {
                pending.ready.run();
            }
            if let Some(hooks) = pending.hooks.get().cloned() {
                session.connect_create_web_view(None, move |_| hooks.create_web_view());
            }
        });
        context.set_automation_allowed(true);
        startup
    }
}

fn automation_application_info() -> ApplicationInfo {
    let application = ApplicationInfo::new();
    application.set_name("Browser");
    application.set_version(
        env!("CARGO_PKG_VERSION_MAJOR")
            .parse()
            .expect("package major version"),
        env!("CARGO_PKG_VERSION_MINOR")
            .parse()
            .expect("package minor version"),
        env!("CARGO_PKG_VERSION_PATCH")
            .parse()
            .expect("package patch version"),
    );
    application
}

impl EngineState {
    async fn open(
        containers: Arc<Containers>,
        presenter: Rc<RefCell<Presenter>>,
        events: UnboundedSender<Event>,
        tab_ids: Arc<AtomicU64>,
        view_inputs: UnboundedSender<EngineInput>,
    ) -> Result<Self, String> {
        let display = wpe_display::new_display()?;
        let automation = crate::automation::Profile::is_enabled();
        let web_context = WebContext::new();
        let startup = automation.then(|| AutomationStartup::listen(&web_context));
        let sessions = Sessions::open(&containers).await.inspect_err(|_| {
            if let Some(startup) = &startup {
                startup.ready.quit();
            }
        })?;
        let automation_opener = Rc::new(std::cell::Cell::new(None));
        let automation_waiting = Rc::new(RefCell::new(Vec::new()));
        let state = Self {
            keycodes: Keycodes::new(&display),
            display,
            // The default context disposes its process pool from libc's exit
            // handlers, which run on GPUI's thread instead of WebKit's.
            web_context,
            presenter,
            sessions,
            #[cfg(feature = "containers")]
            containers: Rc::new(RefCell::new(containers)),
            view_inputs,
            tabs: HashMap::new(),
            unloaded: HashMap::new(),
            osso: osso::OssoTabs::default(),
            windows: HashMap::new(),
            events,
            tab_ids,
            pending: Rc::new(RefCell::new(HashMap::new())),
            passkey_router: PasskeyRouter::default(),
            automation,
            automation_opener,
            automation_waiting,
            printing: Rc::default(),
            paste_clipboard: None,
            copy_clipboard: None,
        };
        if let Some(startup) = startup {
            startup
                .hooks
                .get_or_init(|| AutomationHooks::from_state(&state));
            startup.ready.quit();
        }
        Ok(state)
    }

    fn surface_shown(&mut self, surface: WaylandObject, visible: bool) {
        self.show_osso_surface(surface, visible);
        let shown = self.presenter.borrow_mut().set_shown(surface, visible);
        match shown {
            Ok(Some(notify)) => notify.send(),
            Ok(None) => {}
            Err(error) => log::error!("surface shown: {error}"),
        }
    }

    fn set_tracking_prevention(&self, enabled: bool) {
        for session in self.sessions.iter().chain(self.sessions.private_networks()) {
            session.set_itp_enabled(enabled);
        }
        let read_back: Vec<bool> = self.sessions.iter().map(|s| s.is_itp_enabled()).collect();
        log::info!("webkit ITP enabled: {read_back:?}");
    }

    fn handle(&mut self, command: Command) {
        self.retire_page_overlays(&command);
        let clears_clipboard = match &command {
            Command::Activate(..)
            | Command::Focus { focused: false, .. }
            | Command::Close(_)
            | Command::CloseWindow(..)
            | Command::MoveTabs { .. }
            | Command::Unload(_)
            | Command::Back(_)
            | Command::Forward(_)
            | Command::Reload(_)
            | Command::ReloadBypassCache(_)
            | Command::Load { .. } => true,
            #[cfg(feature = "containers")]
            Command::LoadInContainer { .. } | Command::SetContainer(..) => true,
            _ => false,
        };
        if clears_clipboard {
            self.paste_clipboard = None;
            self.copy_clipboard = None;
        }
        let Some(command) = self.handle_osso(command) else {
            return;
        };
        match command {
            Command::OpenOsso { tab, url } => self.open_osso(tab, &url),
            Command::RestoreOssoZoom(tab) => self.apply_osso_zoom(tab, None),
            Command::Open {
                window,
                tab,
                #[cfg(feature = "containers")]
                container,
                surface,
            } => {
                #[cfg(feature = "containers")]
                self.open_tab(window, tab, container, surface);
                #[cfg(not(feature = "containers"))]
                self.open_tab(window, tab, surface);
            }
            Command::Attach {
                window,
                tab,
                surface,
            } => self.attach(window, tab, surface),
            Command::Close(tab) => self.close(tab),
            Command::Unload(tab) => {
                self.unload(tab);
            }
            Command::SleepIdleTabs {
                window,
                tabs,
                reply,
            } => {
                let _ = reply.send(self.sleep_idle_tabs(window, tabs));
            }
            Command::Wake {
                tab,
                url,
                muted,
                restored,
            } => {
                self.wake(tab, url.as_deref(), muted, restored);
            }
            Command::OpenPrivateWindow(window) => self.sessions.open_private(window),
            Command::CloseWindow(window, reply) => {
                self.close_window(window);
                let _ = reply.send(());
            }
            Command::MoveTabs {
                destination,
                surfaces,
                reply,
            } => {
                let _ = reply.send(self.move_tabs(destination, surfaces));
            }
            #[cfg(feature = "containers")]
            Command::SetContainer(tab, container) => self.set_container(tab, container),
            #[cfg(feature = "containers")]
            Command::LoadInContainer {
                tab,
                container,
                url,
            } => self.load_in_container(tab, container, url),
            Command::Activate(window, tab) => self.activate(window, tab),
            Command::Resize {
                window,
                width,
                height,
                scale,
            } => self.resize(window, width as i32, height as i32, scale),
            Command::SurfaceShown { surface, visible } => self.surface_shown(surface, visible),
            Command::SetTrackingPrevention(enabled) => self.set_tracking_prevention(enabled),
            Command::SetWebsiteAppearance(appearance) => {
                if let Err(error) = wpe_display::set_website_appearance(&self.display, appearance) {
                    log::error!("set website appearance: {error}");
                }
            }
            #[cfg(any(feature = "bookmarks", feature = "history"))]
            Command::BookmarkIcons(urls) => self.query_bookmark_icons(urls),
            Command::ClearFavicons => self.clear_favicons(),
            Command::WindowPreviews { tabs, reply } => self.capture_previews(tabs, reply),
            Command::TrustRejectedCertificate { tab, uri, sha256 } => {
                self.trust_rejected_certificate(tab, &uri, &sha256);
            }
            action => self.dispatch_tab_action(action),
        }
    }

    fn dispatch_tab_action(&mut self, command: Command) {
        match command {
            #[cfg(feature = "panels")]
            Command::Processes { tabs, reply } => {
                let _ = reply.try_send(self.process_snapshot(tabs));
            }
            Command::EnableAgentDialogs(tab) => {
                if let Some(entry) = self.tabs.get_mut(&tab).filter(|t| t.renders_in_background) {
                    entry.dialogs = script_dialog::Dialogs::connect(
                        tab,
                        &entry.web_view,
                        &self.events,
                        true,
                        false,
                    );
                }
            }
            Command::CliPage {
                tab,
                command,
                reply,
            } => self.dispatch_cli_page(tab, command, reply),
            Command::Back(tab) => self.with_tab(tab, |t| t.web_view.go_back()),
            Command::Forward(tab) => self.with_tab(tab, |t| t.web_view.go_forward()),
            Command::Reload(tab) => self.with_tab(tab, |t| t.web_view.reload()),
            Command::ReloadBypassCache(tab) => {
                self.with_tab(tab, |t| t.web_view.reload_bypass_cache())
            }
            Command::Print(tab) => self.print(tab),
            Command::Find(tab, find) => self.with_tab(tab, |t| find::run(&t.web_view, &find)),
            Command::Zoom(tab, factor) => self.with_tab(tab, |t| {
                if let Err(error) = t.zoom.adjust(&t.web_view, factor) {
                    log::error!("Save site zoom: {error:#}");
                }
            }),
            Command::ClearSiteCookies {
                window,
                container,
                url,
            } => self.clear_site_cookies(window, container.as_ref(), &url),
            Command::CopyNavigation {
                from,
                to,
                url,
                saved_history,
            } => self.copy_navigation(from, to, &url, saved_history),
            Command::Stop(tab) => self.with_tab(tab, |t| t.web_view.stop_loading()),
            Command::TabSnapshot { tab, request, crop } => self.with_tab(tab, |t| {
                request_tab_snapshot(&t.web_view, tab, request, crop, self.events.clone());
            }),
            Command::QueryLogins { tab, query, inline } => {
                self.with_tab(tab, |t| {
                    t.query_logins(tab, query, inline, self.events.clone())
                });
            }
            Command::UsePasskey { tab, query } => {
                if let Some(engine_tab) = self.tabs.get(&tab) {
                    engine_tab.use_passkey(tab, query, &self.events);
                }
            }
            Command::FillLogin {
                tab,
                query,
                selection,
            } => {
                self.with_tab(tab, |t| {
                    t.fill_login(tab, query, selection, self.events.clone())
                });
            }
            Command::CancelLogins { tab, query } => {
                if let Some(engine_tab) = self.tabs.get(&tab) {
                    engine_tab.cancel_logins(query);
                }
            }
            Command::SetMuted { tab, muted } => {
                self.with_tab(tab, |t| t.web_view.set_is_muted(muted))
            }
            Command::Load { tab, url } => self.with_tab(tab, |t| t.web_view.load_uri(&url)),
            Command::SetMediaPaused(tab, paused) => self.set_tab_playback(tab, paused),
            Command::Input { tab, input } => {
                if matches!(
                    input,
                    PageInput::Key { pressed: true, .. }
                        | PageInput::PointerButton { pressed: true, .. }
                ) {
                    self.copy_clipboard = None;
                }
                self.send_tab_input(tab, input);
            }
            Command::CopyKey { tab, input } => self.copy_key(tab, input),
            Command::PasteKey { tab, input, text } => self.paste_key(tab, input, text),
            Command::ActivatePageContextMenu {
                tab,
                invocation,
                item,
                paste_text,
            } => {
                self.activate_page_context_menu(tab, invocation, item, paste_text);
            }
            Command::DismissPageContextMenu { tab, invocation } => {
                self.with_tab(tab, |t| t.page_context_menu.dismiss(invocation));
            }
            Command::Focus { tab, focused } => self.with_tab(tab, |t| match focused {
                true => t.view.focus_in(),
                false => t.view.focus_out(),
            }),
            Command::Open { .. }
            | Command::Attach { .. }
            | Command::Close(_)
            | Command::Unload(_)
            | Command::OpenOsso { .. }
            | Command::RestoreOssoZoom(_)
            | Command::SleepIdleTabs { .. }
            | Command::Wake { .. }
            | Command::OpenPrivateWindow(_)
            | Command::CloseWindow(..)
            | Command::MoveTabs { .. }
            | Command::Activate(..)
            | Command::Resize { .. }
            | Command::SurfaceShown { .. }
            | Command::SetTrackingPrevention(_)
            | Command::SetWebsiteAppearance(_)
            | Command::ClearFavicons
            | Command::WindowPreviews { .. }
            | Command::TrustRejectedCertificate { .. } => {
                unreachable!("not a tab-local action")
            }
            #[cfg(any(feature = "bookmarks", feature = "history"))]
            Command::BookmarkIcons(_) => unreachable!("not a tab-local action"),
            #[cfg(feature = "containers")]
            Command::SetContainer(..)
            | Command::UpdateContainers(..)
            | Command::LoadInContainer { .. } => {
                unreachable!("not a tab-local action")
            }
        }
    }

    fn trust_rejected_certificate(&mut self, tab: TabId, uri: &str, sha256: &str) {
        let Some(engine_tab) = self.tabs.get(&tab) else {
            return;
        };
        match engine_tab.connection_signals.trust_rejected_certificate(
            &engine_tab.web_view,
            &self.sessions,
            uri,
            sha256,
        ) {
            Ok(true) => engine_tab.web_view.reload(),
            Ok(false) => (),
            Err(error) => report_failure(
                &self.events,
                format!("Save certificate exception: {error:#}"),
            ),
        }
    }

    fn set_tab_playback(&self, id: TabId, requested: bool) {
        let events = self.events.clone();
        self.with_tab(id, move |tab| {
            tab_media::set_media_paused(&tab.web_view, requested, move |result| {
                send_event(
                    &events,
                    Event::MediaPlayback {
                        tab: id,
                        requested,
                        result,
                    },
                );
            });
        });
    }

    fn favicon_databases(&self) -> impl Iterator<Item = wpe_webkit::FaviconDatabase> {
        self.sessions
            .iter()
            .filter_map(|session| session.website_data_manager())
            .filter_map(|manager| manager.favicon_database())
    }

    fn clear_favicons(&self) {
        for database in self.favicon_databases() {
            database.clear();
        }
        log::debug!("requested WebKit favicon database clearing");
    }

    #[cfg(any(feature = "bookmarks", feature = "history"))]
    fn query_bookmark_icons(&self, urls: Vec<String>) {
        let databases: Vec<_> = self.favicon_databases().collect();
        let events = self.events.clone();
        glib::MainContext::default().spawn_local(async move {
            for url in urls {
                if let Some(png) = find_bookmark_icon(&databases, &url).await {
                    send_event(&events, Event::BookmarkIcon { url, png });
                }
            }
        });
    }

    fn paste_key(&mut self, tab: TabId, input: PageInput, text: Option<String>) {
        if !self.is_active_tab(tab) {
            return;
        }
        self.stage_paste(text);
        // Preserve the real keydown event and the page's ability to cancel
        // the native default action before a paste occurs.
        self.send_tab_input(tab, input);
        self.clear_paste_after_reply(tab);
    }

    fn paste_tab(&mut self, tab: TabId, text: String) {
        if !self.is_active_tab(tab) {
            return;
        }
        self.stage_paste(Some(text));
        self.with_tab(tab, |tab| tab.web_view.execute_editing_command("Paste"));
        self.clear_paste_after_reply(tab);
    }

    fn stage_paste(&mut self, text: Option<String>) {
        self.copy_clipboard = None;
        self.paste_clipboard = None;
        self.paste_clipboard = wpe_display::PasteClipboard::stage(&self.display, text);
    }

    fn clear_paste_after_reply(&self, tab: TabId) {
        if let Some(clipboard) = &self.paste_clipboard {
            self.with_tab(tab, |tab| {
                clipboard.clear_after_web_process_reply(&tab.web_view);
            });
        }
    }

    fn copy_key(&mut self, tab: TabId, input: PageInput) {
        if !self.is_active_tab(tab) {
            return;
        }
        self.arm_copy(tab);
        self.send_tab_input(tab, input);
        self.cancel_copy_after_reply(tab);
    }

    fn arm_copy(&mut self, tab: TabId) {
        self.copy_clipboard = None;
        self.paste_clipboard = None;
        let events = self.events.clone();
        self.copy_clipboard = wpe_display::CopyClipboard::watch(&self.display, move |text| {
            send_event(&events, Event::PageCopiedText { tab, text });
        });
    }

    fn cancel_copy_after_reply(&self, tab: TabId) {
        if let Some(clipboard) = &self.copy_clipboard {
            self.with_tab(tab, |tab| {
                clipboard.cancel_after_web_process_reply(&tab.web_view);
            });
        }
    }

    fn send_tab_input(&mut self, tab: TabId, input: PageInput) {
        let input = self.keycodes.fill(input);
        self.with_tab(tab, |t| {
            if matches!(input, PageInput::PointerButton { pressed: true, .. }) {
                t.page_context_menu.clear();
            }
            dispatch_input(&t.view, input);
        });
    }

    fn retire_page_overlays(&self, command: &Command) {
        let tab = match command {
            Command::Back(tab)
            | Command::Forward(tab)
            | Command::Reload(tab)
            | Command::ReloadBypassCache(tab)
            | Command::Load { tab, .. } => Some(*tab),
            #[cfg(feature = "containers")]
            Command::LoadInContainer { tab, .. } | Command::SetContainer(tab, _) => Some(*tab),
            Command::Activate(window, tab) => self
                .windows
                .get(window)
                .and_then(|layout| layout.active)
                .filter(|previous| previous != tab),
            _ => None,
        };
        if let Some(view) = tab.and_then(|tab| self.tabs.get(&tab)) {
            view.page_context_menu.clear();
            let Some(dialogs) = &view.dialogs else { return };
            if !view.renders_in_background {
                dialogs.cancel();
            } else if dialogs.agent_pending() && !matches!(command, Command::Activate(..)) {
                // Closing the dialog resumes the old script before WebKit reports LoadStarted.
                dialogs.invalidate();
            }
        }
    }

    fn activate_page_context_menu(
        &mut self,
        tab: TabId,
        invocation: u64,
        item: u32,
        paste_text: Option<String>,
    ) {
        if !self.is_active_tab(tab) {
            return;
        }
        let selection = self
            .tabs
            .get(&tab)
            .and_then(|t| t.page_context_menu.take_selection(invocation, item));
        match selection {
            Some(page_context_menu::Selection::Native(item)) => {
                let writes_clipboard = page_context_menu::writes_plain_text_clipboard(&item);
                if writes_clipboard {
                    self.arm_copy(tab);
                } else {
                    self.copy_clipboard = None;
                }
                page_context_menu::activate_native(item);
                if writes_clipboard {
                    self.cancel_copy_after_reply(tab);
                }
            }
            Some(page_context_menu::Selection::BackgroundLink(url)) => {
                self.with_tab(tab, |t| {
                    t.open_hooks.open_related(&t.web_view, tab, Some(url));
                });
            }
            Some(page_context_menu::Selection::Paste) => {
                if let Some(text) = paste_text {
                    self.paste_tab(tab, text);
                }
            }
            None => {}
        }
    }

    /// A tab has only one print dialog at a time.
    fn print(&self, tab: TabId) {
        self.with_tab(tab, |t| {
            if !self.printing.borrow_mut().insert(tab) {
                return;
            }
            let (printing, events) = (self.printing.clone(), self.events.clone());
            let page = print::print_page(t.web_view.clone());
            glib::MainContext::ref_thread_default().spawn_local(async move {
                if let Err(reason) = page.await {
                    log::warn!("print tab {tab}: {reason}");
                    send_event(&events, Event::PrintFailed { tab, reason });
                }
                printing.borrow_mut().remove(&tab);
            });
        });
    }

    fn with_tab(&self, tab: TabId, f: impl FnOnce(&EngineTab)) {
        match self.tabs.get(&tab) {
            Some(engine_tab) => f(engine_tab),
            None => log::warn!("webkit engine: no tab {tab}"),
        }
    }

    fn open_tab(
        &mut self,
        window: WindowId,
        tab: TabId,
        #[cfg(feature = "containers")] container: Option<ContainerId>,
        surface: WaylandObject,
    ) -> Option<WebView> {
        let private_window = self.sessions.private(window).map(|_| window);
        #[cfg(feature = "containers")]
        let container = if private_window.is_some() {
            None
        } else {
            container
        };
        #[cfg(not(feature = "containers"))]
        let container = None;
        let (web_view, view) = self.build_view(window, container.as_ref()).ok()?;
        if self.automation {
            self.automation_opener.set(Some(tab));
            for pending_tab in std::mem::take(&mut *self.automation_waiting.borrow_mut()) {
                send_event(
                    &self.events,
                    Event::Opened {
                        tab: pending_tab,
                        opener: tab,
                        background_url: None,
                    },
                );
            }
        }
        if let Err(error) = self.presenter.borrow_mut().add(&view, surface) {
            report_failure(&self.events, format!("tab {tab} surface: {error}"));
            return None;
        }
        let hooks = self.open_hooks(
            #[cfg(feature = "containers")]
            container,
            private_window,
        );
        let engine_tab = hooks.connect_tab(tab, web_view.clone(), view);
        self.register_attached_tab(window, tab, engine_tab, surface);
        Some(web_view)
    }

    fn build_view(
        &self,
        window: WindowId,
        container: Option<&ContainerId>,
    ) -> Result<(WebView, wpe_platform::View), ()> {
        self.create_view(window, container)
            .map_err(|error| report_failure(&self.events, error))
    }

    fn create_view(
        &self,
        window: WindowId,
        container: Option<&ContainerId>,
    ) -> Result<(WebView, wpe_platform::View), String> {
        let session = self.sessions.find_for_window(window, container);
        let session = session.ok_or_else(|| format!("unknown container {container:?}"))?;
        let private = self.sessions.private(window).is_some();
        let manager = session_content_manager(private || self.automation, &self.sessions.cosmetic);
        session.add_site_filter(&manager);
        let web_view = WebView::builder()
            .display(&self.display)
            .web_context(&self.web_context)
            .network_session(&session.network)
            .user_content_manager(&manager)
            .build();
        #[cfg(feature = "containers")]
        self.apply_container_user_agent(&web_view, container);
        let view = web_view.wpe_view().ok_or("WebView has no WPEView")?;
        Ok((web_view, view))
    }

    fn register_attached_tab(
        &mut self,
        window: WindowId,
        tab: TabId,
        mut engine_tab: EngineTab,
        surface: WaylandObject,
    ) -> Option<EngineTab> {
        self.windows
            .entry(window)
            .or_default()
            .resize_view(&engine_tab.view);
        // A new view starts unmapped; only browser-cli tabs are mapped here.
        if engine_tab.renders_in_background {
            engine_tab.view.map();
        } else {
            engine_tab.view.unmap();
        }
        engine_tab.window = Some(window);
        engine_tab.surface = Some(surface);
        #[cfg(feature = "containers")]
        send_event(
            &self.events,
            Event::ContainerChanged {
                tab,
                container: engine_tab.container.clone(),
            },
        );
        self.tabs.insert(tab, engine_tab)
    }

    fn close(&mut self, tab: TabId) {
        self.close_osso(tab);
        self.unloaded.remove(&tab);
        if let Some(engine_tab) = self.tabs.remove(&tab) {
            self.clear_active_tab(engine_tab.window, tab);
            self.presenter.borrow_mut().remove(&engine_tab.view);
            engine_tab.close();
        } else if let Some(engine_tab) = self.pending.borrow_mut().remove(&tab) {
            self.presenter.borrow_mut().remove_pending(&engine_tab.view);
            engine_tab.close();
        }
        send_event(&self.events, Event::Closed(tab));
    }

    /// Stops presenting every tab before the thread exits.
    fn close_all(&mut self) {
        self.close_all_osso();
        let mut tabs: Vec<TabId> = self.tabs.keys().copied().collect();
        tabs.extend(self.pending.borrow().keys().copied());
        for tab in tabs {
            self.close(tab);
        }
    }

    fn attach(&mut self, window: WindowId, tab: TabId, surface: WaylandObject) {
        let Some(engine_tab) = self.pending.borrow_mut().remove(&tab) else {
            if !self.attach_osso(window, tab, surface) {
                log::warn!("no pending tab {tab} to attach");
            }
            return;
        };
        self.presenter.borrow_mut().remove_pending(&engine_tab.view);
        if let Err(error) = self.presenter.borrow_mut().add(&engine_tab.view, surface) {
            report_failure(&self.events, format!("tab {tab} surface: {error}"));
            engine_tab.close();
            send_event(&self.events, Event::Closed(tab));
            return;
        }
        #[cfg(feature = "containers")]
        let mut engine_tab = engine_tab;
        #[cfg(feature = "containers")]
        let route = engine_tab.route_after_attach.take();
        self.register_attached_tab(window, tab, engine_tab, surface);
        #[cfg(feature = "containers")]
        if let Some(route) = route {
            self.route_tab(route);
        }
    }

    fn open_hooks(
        &self,
        #[cfg(feature = "containers")] container: Option<ContainerId>,
        private_window: Option<WindowId>,
    ) -> OpenHooks {
        OpenHooks {
            cosmetic: self.sessions.cosmetic.clone(),
            zoom: self.sessions.zoom_store(private_window),
            #[cfg(feature = "containers")]
            container,
            private_window,
            #[cfg(feature = "containers")]
            containers: self.containers.clone(),
            view_inputs: self.view_inputs.clone(),
            events: self.events.clone(),
            tab_ids: self.tab_ids.clone(),
            pending: self.pending.clone(),
            presenter: self.presenter.clone(),
            passkey_router: self.passkey_router.clone(),
            automation: self.automation,
        }
    }
}

fn session_content_manager(
    without_enpass: bool,
    cosmetic: &UserContentFilter,
) -> UserContentManager {
    let manager = if without_enpass {
        UserContentManager::new()
    } else {
        enpass_content_manager()
    };
    manager.add_filter(cosmetic);
    manager
}

#[derive(Clone)]
struct OpenHooks {
    cosmetic: UserContentFilter,
    zoom: Rc<RefCell<site_zoom::SiteZoom>>,
    #[cfg(feature = "containers")]
    container: Option<ContainerId>,
    private_window: Option<WindowId>,
    #[cfg(feature = "containers")]
    containers: Rc<RefCell<Arc<Containers>>>,
    view_inputs: UnboundedSender<EngineInput>,
    events: UnboundedSender<Event>,
    tab_ids: Arc<AtomicU64>,
    pending: Rc<RefCell<HashMap<TabId, EngineTab>>>,
    presenter: Rc<RefCell<Presenter>>,
    passkey_router: PasskeyRouter,
    automation: bool,
}

// WPE disables this by default. WebKit applies it only when the page is visually idle.
fn throttle_hidden_timers(view: &WebView) {
    thread_local! {
        static THROTTLE: wpe_webkit::Feature = {
            let features = wpe_webkit::Settings::all_features().expect("WebKit feature list");
            (0..features.length())
                .filter_map(|index| features.get(index))
                .find(|feature| feature.identifier().as_deref() == Some("HiddenPageDOMTimerThrottling"))
                .expect("WPE must support hidden page DOM timer throttling")
        };
    }
    let settings = view.settings().expect("WebKit view settings");
    THROTTLE.with(|feature| settings.set_feature_enabled(feature, true));
}

impl OpenHooks {
    /// Private and automation views get no password manager, site-trust approval or persisted page identity.
    fn ephemeral(&self) -> bool {
        self.private_window.is_some() || self.automation
    }

    fn open_related(
        &self,
        source: &WebView,
        opener: TabId,
        background_url: Option<String>,
    ) -> WebView {
        let tab = self.tab_ids.fetch_add(1, Ordering::Relaxed);
        let web_view = WebView::builder()
            .related_view(source)
            .user_content_manager(&session_content_manager(self.ephemeral(), &self.cosmetic))
            .is_controlled_by_automation(self.automation)
            .build();
        if let Err(error) = self.register_pending_tab(tab, &web_view) {
            report_failure(&self.events, error);
            return web_view;
        }
        send_event(
            &self.events,
            Event::Opened {
                tab,
                opener,
                background_url,
            },
        );
        web_view
    }

    fn register_pending_tab(&self, tab: TabId, web_view: &WebView) -> Result<(), String> {
        let view = web_view
            .wpe_view()
            .ok_or_else(|| format!("opened tab {tab} has no WPEView"))?;
        self.presenter
            .borrow_mut()
            .add_pending(&view)
            .map_err(|error| format!("opened tab {tab}: {error}"))?;
        let mut engine_tab = self.connect_tab(tab, web_view.clone(), view);
        engine_tab.window = self.private_window;
        self.pending.borrow_mut().insert(tab, engine_tab);
        Ok(())
    }

    fn connect_tab(&self, tab: TabId, web_view: WebView, view: wpe_platform::View) -> EngineTab {
        throttle_hidden_timers(&web_view);
        let tx = self.events.clone();
        wpe_display::connect_cursor(&view, move |cursor| {
            send_event(&tx, Event::Cursor { tab, cursor });
        });
        let close_handler = connect_signals(tab, &web_view, &self.events, self.clone());
        let connection_signals =
            site_connection::connect_signals(tab, &web_view, &self.events, !self.ephemeral());
        let passkeys = if self.ephemeral() {
            ViewPasskeyState::default()
        } else {
            #[cfg(feature = "containers")]
            let automatic = crate::APP_ID == "browser"
                && self.container.as_deref() != Some(crate::containers::AGENT_CONTAINER);
            #[cfg(not(feature = "containers"))]
            let automatic = false;
            connect_enpass(
                tab,
                &web_view,
                &self.passkey_router,
                &self.events,
                automatic,
            )
        };
        let page_context_menu =
            page_context_menu::PageContextMenu::connect(tab, &web_view, &self.events);
        #[cfg(feature = "containers")]
        let agent = self.container.as_deref() == Some(crate::containers::AGENT_CONTAINER);
        #[cfg(not(feature = "containers"))]
        let agent = !cfg!(feature = "panels");
        shared_view::install_controls(&web_view);
        let cli_driven = agent && !self.ephemeral();
        if cli_driven {
            shared_view::install_runtime(&web_view);
            redirects::log(tab, &web_view);
        }
        let reports_downloads = !agent && !self.automation;
        let reporter = reports_downloads.then(|| downloads::Reporter {
            tab,
            events: self.events.clone(),
            private: self.ephemeral(),
        });
        let downloads = (cli_driven || reports_downloads)
            .then(|| glib::user_special_dir(glib::UserDirectory::Downloads))
            .and_then(|directory| downloads::Downloads::connect(&web_view, directory, reporter));
        // Only tabs created by a signed CLI session can receive Agent replies.
        let dialogs = if agent {
            None
        } else {
            script_dialog::Dialogs::connect(tab, &web_view, &self.events, false, self.ephemeral())
        };
        let failed_requests = failed_requests::FailedRequests::connect(&web_view);
        EngineTab {
            zoom: view_zoom::ViewZoom::connect(&web_view, self.zoom.clone()),
            #[cfg(feature = "containers")]
            container: self.container.clone(),
            window: None,
            #[cfg(feature = "containers")]
            route_after_attach: None,
            session_storage: session_storage::SessionStorage::follow(tab, &web_view, &self.events),
            web_view,
            view,
            surface: None,
            close_handler,
            connection_signals,
            page_context_menu,
            open_hooks: self.clone(),
            dialogs,
            failed_requests,
            downloads,
            cli_pointer: Default::default(),
            passkeys,
            passkey_router: self.passkey_router.clone(),
            renders_in_background: cli_driven,
        }
    }
}

fn connect_page_copy(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) {
    let manager = view
        .user_content_manager()
        .expect("WebView content manager");
    let display = view
        .wpe_view()
        .and_then(|view| view.display())
        .expect("WebView display");
    let token = glib::uuid_string_random().to_string();
    let source = include_str!("../assets/page-copy.js").replace("__BROWSER_COPY_TOKEN__", &token);
    let tx = events.clone();
    manager.connect_script_message_received(Some("browserCopy"), move |_, value| {
        if !value.is_string() || value.to_str() != token {
            return;
        }
        if let Some(text) = wpe_display::copied_text(&display) {
            send_event(&tx, Event::PageCopiedText { tab, text });
        }
    });
    if !manager.register_script_message_handler("browserCopy", None) {
        log::error!("could not register website copy handler for tab {tab}");
        return;
    }
    manager.add_script(&UserScript::new(
        &source,
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        &[],
        &[],
    ));
}

fn connect_signals(
    tab: TabId,
    web_view: &WebView,
    events: &UnboundedSender<Event>,
    hooks: OpenHooks,
) -> glib::SignalHandlerId {
    let private = hooks.ephemeral();
    let tx = events.clone();
    web_view.connect_title_notify(move |web_view| {
        // A terminated process clears both properties without navigating.
        if web_view.uri().is_none_or(|uri| uri.is_empty()) {
            return;
        }
        let title = web_view.title().map(String::from).unwrap_or_default();
        send_page_identity(&tx, Event::Title { tab, title }, private);
    });
    if crate::APP_ID == "browser" && !hooks.automation {
        connect_page_copy(tab, web_view, events);
        connect_print_request(tab, web_view, events);
        media_permission::connect(tab, web_view, events);
    }
    connect_navigation_signals(tab, web_view, events, private);
    if !private {
        session_history::connect_history_signals(tab, web_view, events);
    }
    connect_favicon_signals(tab, web_view, events, private);
    connect_state_signals(tab, web_view, events);
    find::connect(tab, web_view, events);
    tab_unload::connect_capture_signals(tab, web_view, events);
    send_navigation(tab, web_view, events);
    #[cfg(feature = "containers")]
    if !private {
        hooks.connect_site_routes(tab, web_view);
    }
    file_chooser::connect_file_chooser(web_view, file_chooser::ZENITY);
    let inputs = hooks.view_inputs.clone();
    connect_open_signals(tab, web_view, hooks);
    let tx = events.clone();
    web_view.connect_close(move |view| {
        // The driver enumerates views again without waiting for the GPUI thread.
        if view.is_controlled_by_automation() {
            if inputs
                .unbounded_send(EngineInput::CloseControlled(tab))
                .is_err()
            {
                log::warn!("cannot close controlled tab {tab}; engine stopped");
            }
        } else {
            send_event(&tx, Event::CloseRequested(tab));
        }
    })
}

/// Finds a function that only the patched engine has (`prototypes/wpe-webgpu`): Browser links to
/// the system's WPE WebKit.
fn engine_function(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: `name` is a C string, and the lookup has no other requirements.
    let function = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!function.is_null()).then_some(function)
}

/// Only the patched engine has this signal (`prototypes/wpe-webgpu/print.patch`).
fn connect_print_request(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    const SIGNAL: &str = "print-requested";
    if SignalId::lookup(SIGNAL, web_view.type_()).is_none() {
        return;
    }
    let events = events.clone();
    web_view.connect_local(SIGNAL, false, move |_| {
        send_event(&events, Event::PrintRequested(tab));
        None
    });
}

fn connect_navigation_signals(
    tab: TabId,
    web_view: &WebView,
    events: &UnboundedSender<Event>,
    private: bool,
) {
    let tx = events.clone();
    web_view.connect_uri_notify(move |web_view| {
        if let Some(uri) = web_view.uri().filter(|uri| !uri.is_empty()) {
            send_page_identity(
                &tx,
                Event::Uri {
                    tab,
                    uri: uri.into(),
                },
                private,
            );
        }
        send_navigation(tab, web_view, &tx);
    });
    let tx = events.clone();
    web_view.connect_load_changed(move |web_view, event| {
        if matches!(
            event,
            wpe_webkit::LoadEvent::Committed | wpe_webkit::LoadEvent::Finished
        ) {
            send_navigation(tab, web_view, &tx);
        }
    });
}

fn connect_state_signals(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    let tx = events.clone();
    web_view.connect_is_loading_notify(move |web_view| {
        send_loading(tab, web_view, &tx);
    });
    let tx = events.clone();
    web_view.connect_is_playing_audio_notify(move |web_view| {
        send_audio(tab, web_view, &tx);
    });
    let tx = events.clone();
    web_view.connect_is_muted_notify(move |web_view| {
        send_audio(tab, web_view, &tx);
    });
    send_loading(tab, web_view, events);
    send_audio(tab, web_view, events);
}

fn connect_favicon_signals(
    tab: TabId,
    web_view: &WebView,
    events: &UnboundedSender<Event>,
    private: bool,
) {
    // The native icon request can finish after the page has selected an inline icon.
    let inline = Rc::new(Cell::new(false));
    if !private {
        inline_favicon::connect(tab, web_view, events, inline.clone());
    }
    let tx = events.clone();
    let active = inline.clone();
    web_view.connect_load_changed(move |view, event| match event {
        wpe_webkit::LoadEvent::Committed => active.set(false),
        wpe_webkit::LoadEvent::Finished => restore_cached_favicon(tab, view, &tx, active.clone()),
        _ => {}
    });
    let tx = events.clone();
    web_view.connect_page_icons_notify(move |view| {
        if !inline.get() {
            send_favicon(tab, view, &tx);
        }
    });
    send_favicon(tab, web_view, events);
}

fn send_navigation(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    send_event(
        events,
        Event::Navigation {
            tab,
            can_back: web_view.can_go_back(),
            can_forward: web_view.can_go_forward(),
        },
    );
}

fn send_loading(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    send_event(
        events,
        Event::Loading {
            tab,
            loading: web_view.is_loading(),
        },
    );
}

fn send_audio(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    send_event(
        events,
        Event::Audio {
            tab,
            playing: web_view.is_playing_audio(),
            muted: web_view.is_muted(),
        },
    );
}

fn send_favicon(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    let png = web_view.page_icons().as_ref().and_then(encode_favicon);
    let uri = png.as_ref().and_then(|_| web_view.uri()).map(String::from);
    send_event(events, Event::Favicon { tab, uri, png });
}

fn restore_cached_favicon(
    tab: TabId,
    web_view: &WebView,
    events: &UnboundedSender<Event>,
    inline: Rc<Cell<bool>>,
) {
    // WebKit may not restore page-icons when returning to a cached page.
    let Some(uri) = web_view.uri() else {
        return;
    };
    let Some(database) = web_view
        .network_session()
        .and_then(|session| session.website_data_manager())
        .and_then(|manager| manager.favicon_database())
    else {
        return;
    };
    let web_view = web_view.downgrade();
    let events = events.clone();
    glib::MainContext::default().spawn_local(async move {
        let subject = format!("tab {tab}");
        let icons = query_cached_icons(subject, &database, &uri).await;
        let Some(view) = web_view.upgrade() else {
            return;
        };
        if inline.get() || view.uri().as_ref() != Some(&uri) {
            return;
        }
        // Prefer the current property if WebKit has supplied an icon meanwhile.
        if view.page_icons().is_some_and(|icons| icons.length() > 0) {
            return;
        }
        if let Some(png) = icons.as_ref().and_then(encode_favicon) {
            send_event(
                &events,
                Event::Favicon {
                    tab,
                    uri: Some(uri.into()),
                    png: Some(png),
                },
            );
        }
    });
}

#[cfg(any(feature = "bookmarks", feature = "history"))]
async fn find_bookmark_icon(
    databases: &[wpe_webkit::FaviconDatabase],
    url: &str,
) -> Option<Arc<Vec<u8>>> {
    for database in databases {
        let icons = query_cached_icons("bookmark", database, url).await;
        if let Some(png) = icons.as_ref().and_then(encode_favicon) {
            return Some(png);
        }
    }
    None
}

async fn query_cached_icons(
    subject: impl std::fmt::Display,
    database: &wpe_webkit::FaviconDatabase,
    uri: &str,
) -> Option<wpe_webkit::ImageList> {
    use wpe_webkit::FaviconDatabaseError::{FaviconNotFound, FaviconUnknown};
    match database.page_icons_future(uri).await {
        Ok(icons) => Some(icons),
        Err(error) => {
            if !error.matches(FaviconNotFound) && !error.matches(FaviconUnknown) {
                log::warn!("webkit favicon lookup for {subject}: {error}");
            }
            None
        }
    }
}

fn connect_open_signals(tab: TabId, web_view: &WebView, hooks: OpenHooks) {
    let create_hooks = hooks.clone();
    web_view.connect_create(move |source, action| {
        let mut action = action.clone();
        log::debug!(
            "webkit create signal: opener={tab} navigation={:?} button={} modifiers={:#x}",
            action.navigation_type(),
            action.mouse_button(),
            action.modifiers()
        );
        create_hooks.open_related(source, tab, None)
    });
    web_view.connect_decide_policy(move |source, decision, decision_type| {
        intercept_background_link(source, tab, decision, decision_type, &hooks)
    });
}

fn intercept_background_link(
    source: &WebView,
    opener: TabId,
    decision: &wpe_webkit::PolicyDecision,
    decision_type: PolicyDecisionType,
    hooks: &OpenHooks,
) -> bool {
    if decision_type != PolicyDecisionType::NavigationAction {
        return false;
    }
    let Some(navigation) = decision.downcast_ref::<NavigationPolicyDecision>() else {
        return false;
    };
    let Some(mut action) = navigation.navigation_action() else {
        return false;
    };
    let navigation_type = action.navigation_type();
    let mouse_button = action.mouse_button();
    let modifiers = action.modifiers();
    log::debug!(
        "webkit policy: opener={opener} type={navigation_type:?} button={mouse_button} modifiers={modifiers:#x}"
    );
    if navigation_type != NavigationType::LinkClicked {
        return false;
    }
    if !opens_in_background(mouse_button, modifiers) {
        return false;
    }
    let Some(url) = action.request().and_then(|request| request.uri()) else {
        return false;
    };
    decision.ignore();
    hooks.open_related(source, opener, Some(url.into()));
    true
}

fn send_page_identity(events: &UnboundedSender<Event>, event: Event, private: bool) {
    if private {
        emit_event(events, event);
    } else {
        send_event(events, event);
    }
}

fn send_event(events: &UnboundedSender<Event>, event: Event) {
    match &event {
        Event::Favicon { tab, png, .. } => {
            log::debug!(
                "webkit event: Favicon {{ tab: {tab}, present: {} }}",
                png.is_some()
            );
        }
        #[cfg(any(feature = "bookmarks", feature = "history"))]
        Event::BookmarkIcon { url, .. } => {
            log::debug!("webkit event: BookmarkIcon {{ url: {url:?} }}")
        }
        Event::TabSnapshot {
            tab,
            request,
            pixels,
        } => {
            let size = pixels.as_ref().map(|(_, width, height)| (width, height));
            log::debug!("webkit snapshot: tab={tab}, request={request}, size={size:?}");
        }
        Event::PageCopiedText { tab, .. } => {
            log::debug!("webkit event: PageCopiedText {{ tab: {tab} }}");
        }
        Event::SessionHistory { tab, .. } => {
            log::debug!("webkit event: SessionHistory {{ tab: {tab} }}")
        }
        Event::SessionStorage { tab, .. } => {
            log::debug!("webkit event: SessionStorage {{ tab: {tab} }}")
        }
        Event::Opened {
            tab,
            opener,
            background_url,
        } => {
            let background = background_url.is_some();
            log::debug!(
                "webkit event: Opened {{ tab: {tab}, opener: {opener}, background: {background} }}"
            );
        }
        _ => log::debug!("webkit event: {event:?}"),
    }
    emit_event(events, event);
}

pub(crate) fn emit_event(events: &UnboundedSender<Event>, event: Event) {
    if events.unbounded_send(event).is_err() {
        log::debug!("webkit event receiver is gone");
    }
}

const CONTROL_MASK: u32 = wpe_platform::Modifiers::KEYBOARD_CONTROL.bits();

/// Middle-click or Ctrl+click opens a link as a background child tab.
fn opens_in_background(mouse_button: u32, modifiers: u32) -> bool {
    mouse_button == 2 || modifiers & CONTROL_MASK != 0
}

fn encode_favicon(icons: &wpe_webkit::ImageList) -> Option<Arc<Vec<u8>>> {
    let image = (0..icons.length())
        .filter_map(|index| icons.get(index))
        .min_by_key(|image| {
            u64::from(image.width().abs_diff(32)) + u64::from(image.height().abs_diff(32))
        })?;
    if let Some(bytes) = image.as_bytes() {
        log::debug!(
            "webkit favicon raw: {}x{} stride={} first={:?}",
            image.width(),
            image.height(),
            image.stride(),
            bytes.get(0..4)
        );
    }
    match favicon_to_png(&image) {
        Ok(png) => Some(Arc::new(png)),
        Err(error) => {
            log::warn!("webkit favicon for tab: {error}");
            None
        }
    }
}

fn request_tab_snapshot(
    view: &WebView,
    tab: TabId,
    request: u64,
    crop: u8,
    events: UnboundedSender<Event>,
) {
    view.snapshot(
        wpe_webkit::SnapshotRegion::Visible,
        wpe_webkit::SnapshotOptions::empty(),
        None::<&gio::Cancellable>,
        move |result| {
            let pixels = result
                .map_err(|error| error.to_string())
                .and_then(|image| encode_tab_snapshot(&image, crop))
                .map_err(|error| log::debug!("snapshot of tab {tab}: {error}"))
                .ok();
            send_event(
                &events,
                Event::TabSnapshot {
                    tab,
                    request,
                    pixels,
                },
            );
        },
    );
}

fn encode_tab_snapshot(image: &wpe_webkit::Image, crop: u8) -> Result<(Vec<u8>, u32, u32), String> {
    let (layout, source) = validate_favicon_layout(image)?;
    let (visible_width, width, height) =
        snapshot_size(layout.width, layout.height, crop).ok_or("snapshot has no pixels")?;
    let rgba = sample_snapshot(&layout, &source, (visible_width, width, height));
    let png = encode_rgba_png(width, height, &rgba)?;
    Ok((png, width, height))
}

/// A full-size PNG of a snapshot, for browser-cli screenshots.
fn encode_full_snapshot(image: &wpe_webkit::Image) -> Result<Vec<u8>, String> {
    let (layout, source) = validate_favicon_layout(image)?;
    let (width, height) = (layout.width, layout.height);
    if width == 0 || height == 0 {
        return Err("snapshot has no pixels".into());
    }
    let rgba = sample_snapshot(&layout, &source, (width, width, height));
    encode_rgba_png(width, height, &rgba)
}

/// The cropped source width and the encoded size of a tab snapshot: `crop`
/// percent (at most 99) is cut from the right, then the image is scaled to
/// at most 800 px per side, keeping the aspect ratio.
fn snapshot_size(source_width: u32, source_height: u32, crop: u8) -> Option<(u32, u32, u32)> {
    const MAX_WIDTH: u32 = 800;
    if source_width == 0 || source_height == 0 {
        return None;
    }
    let visible_width = (source_width * u32::from(100 - crop.min(99)) / 100).max(1);
    let width = visible_width.min(MAX_WIDTH);
    let height = (source_height * width / visible_width).clamp(1, MAX_WIDTH);
    Some((visible_width, width, height))
}

fn sample_snapshot(layout: &FaviconLayout, source: &[u8], size: (u32, u32, u32)) -> Vec<u8> {
    let (visible_width, width, height) = size;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let row = (y * layout.height / height) as usize * layout.stride;
        for x in 0..width {
            let start = row + (x * visible_width / width) as usize * 4;
            let [b, g, r, a] = source[start..start + 4]
                .try_into()
                .expect("four pixel channels");
            rgba.extend_from_slice(&[
                unpremultiply(r, a),
                unpremultiply(g, a),
                unpremultiply(b, a),
                a,
            ]);
        }
    }
    rgba
}

fn favicon_to_png(image: &wpe_webkit::Image) -> Result<Vec<u8>, String> {
    let (layout, source) = validate_favicon_layout(image)?;
    let rgba = bgra_to_rgba(&layout, &source);
    encode_rgba_png(layout.width, layout.height, &rgba)
}

struct FaviconLayout {
    width: u32,
    height: u32,
    stride: usize,
    row_bytes: usize,
}

fn validate_favicon_layout(
    image: &wpe_webkit::Image,
) -> Result<(FaviconLayout, glib::Bytes), String> {
    let layout = FaviconLayout::new(image.width(), image.height(), image.stride())?;
    let source = image.as_bytes().ok_or("favicon has no pixel bytes")?;
    layout.ensure_covers(source.len())?;
    Ok((layout, source))
}

impl FaviconLayout {
    fn new(width: i32, height: i32, stride: u32) -> Result<Self, String> {
        let width = u32::try_from(width).map_err(|error| format!("favicon width: {error}"))?;
        let height = u32::try_from(height).map_err(|error| format!("favicon height: {error}"))?;
        let stride = usize::try_from(stride).map_err(|error| format!("favicon stride: {error}"))?;
        let row_bytes = usize::try_from(width)
            .map_err(|error| format!("favicon width: {error}"))?
            .checked_mul(4)
            .ok_or("favicon row is too large")?;
        if stride < row_bytes {
            return Err("favicon stride is shorter than its pixel row".into());
        }
        Ok(Self {
            width,
            height,
            stride,
            row_bytes,
        })
    }

    /// Rejects pixel buffers too short for every row at this stride.
    fn ensure_covers(&self, len: usize) -> Result<(), String> {
        let required = self
            .stride
            .checked_mul(self.height as usize)
            .ok_or("favicon image is too large")?;
        if len < required {
            return Err("favicon pixel bytes are shorter than its stride and height".into());
        }
        Ok(())
    }
}

fn bgra_to_rgba(layout: &FaviconLayout, source: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(layout.row_bytes * layout.height as usize);
    for row in source
        .chunks_exact(layout.stride)
        .take(layout.height as usize)
    {
        for pixel in row[..layout.row_bytes].as_chunks::<4>().0 {
            let [blue, green, red, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
            rgba.extend_from_slice(&[
                unpremultiply(red, alpha),
                unpremultiply(green, alpha),
                unpremultiply(blue, alpha),
                alpha,
            ]);
        }
    }
    rgba
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .map_err(|error| format!("PNG header: {error}"))?
        .write_image_data(rgba)
        .map_err(|error| format!("PNG data: {error}"))?;
    Ok(png)
}

fn unpremultiply(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    ((u16::from(channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha)).min(255) as u8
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
    use super::*;

    #[test]
    #[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
    fn address_fill_matches_mistral_controls_and_consumes_one_click() {
        use futures::StreamExt as _;
        use page_context_menu::tests::{fixture_view_with, wait_for_load};
        const FORM: &str = r#"<!doctype html><style>body{margin:0}input{box-sizing:border-box;width:260px;height:40px}</style><form>
            <input name=address_line1><input name=city><input name=zipcode>
            <label for=c>Country<span aria-hidden=true> *</span></label><button type=button id=c role=combobox>Country</button>
            <select><option value=CA>Canada</option><option value=US>United States</option></select>
            <label for=s>State<span aria-hidden=true> *</span></label><button type=button id=s role=combobox>State</button>
            <select><option></option><option>Texas</option></select><input placeholder='Gift code'>
            </form>"#;
        const ADDRESS: &str = r#"{"street":"1 Test St","city":"Austin","postalCode":"78701","state":"Texas","country":"US"}"#;
        glib::MainContext::default().block_on(async {
            let view = fixture_view_with(&enpass_content_manager());
            let (events, rx) = unbounded();
            // A visible Agent-container tab does not allow automatic passwords.
            let state = connect_enpass(1, &view, &Default::default(), &events, false);
            wait_for_load(&view, || view.load_html(FORM, Some("http://localhost/"))).await;
            let binding = state.borrow().login_binding(&view).unwrap();
            view.evaluate_javascript_future("document.querySelector('input').focus()", None, None)
                .await
                .unwrap();
            for pressed in [true, false] {
                dispatch_input(
                    &view.wpe_view().unwrap(),
                    PageInput::PointerButton {
                        pressed,
                        button: 1,
                        x: 240.,
                        y: 20.,
                        count: 1,
                        modifiers: 0,
                    },
                );
            }
            let timeout = glib::timeout_future(std::time::Duration::from_secs(3));
            let mut clicks = rx.filter_map(|event| {
                futures::future::ready(match event {
                    Event::OpenInlineLogins { target, .. } => Some(target),
                    _ => None,
                })
            });
            let futures::future::Either::Left((Some(target), _)) =
                futures::future::select(clicks.next(), timeout).await
            else {
                panic!("no native address picker after trusted click");
            };
            assert_eq!(target.document, binding.document);
            let request = target.address_request.unwrap();
            assert!(!evaluate_address_fill(&view, &binding, "old", ADDRESS).await);
            assert!(evaluate_address_fill(&view, &binding, &request, ADDRESS).await);
            assert!(!evaluate_address_fill(&view, &binding, &request, ADDRESS).await);
            let fields = view
                .evaluate_javascript_future(
                    "Array.from(document.querySelectorAll('input,select'), el => el.value)",
                    None,
                    None,
                )
                .await
                .unwrap();
            assert_eq!(
                fields.to_json(0).unwrap().as_str(),
                r#"["1 Test St","Austin","78701","US","Texas",""]"#
            );
        });
    }

    #[test]
    fn inline_login_bounds_zoom_and_clip_to_the_native_view() {
        let request: BoundPasskeyMessage = serde_json::from_value(serde_json::json!({
            "type": "open_logins", "document_id": "doc", "document_origin": "https://example.test",
            "username_only": true, "webauthn": false,
            "field_bounds": {"left": 40.5, "top": 108, "right": 240.5, "bottom": 140}
        }))
        .unwrap();
        let PasskeyMessage::OpenLogins { field_bounds, .. } = request.message else {
            panic!("expected an inline login request");
        };
        let bounds = field_bounds.visible_bounds(1.5, 800, 600).unwrap();
        assert_eq!(bounds.origin, point(px(60.75), px(162.)));
        assert_eq!(bounds.bottom_right(), point(px(360.75), px(210.)));

        let partial = CssFieldBounds {
            left: -10.,
            top: 280.,
            right: 500.,
            bottom: 312.,
        };
        let clipped = partial.visible_bounds(2., 800, 600).unwrap();
        assert_eq!(clipped.origin, point(px(0.), px(560.)));
        assert_eq!(clipped.bottom_right(), point(px(800.), px(600.)));
    }

    #[test]
    fn inline_login_bounds_reject_invalid_or_invisible_fields() {
        for right in [10., 9., f64::NAN, f64::MAX] {
            let field = CssFieldBounds {
                left: 10.,
                top: 20.,
                right,
                bottom: 52.,
            };
            assert!(field.visible_bounds(1., 800, 600).is_none());
        }
        let offscreen = CssFieldBounds {
            left: 10.,
            top: 300.,
            right: 210.,
            bottom: 332.,
        };
        assert!(offscreen.visible_bounds(2., 800, 600).is_none());
    }

    #[test]
    fn credentials_bind_only_to_the_committed_origin() {
        let committed = Some("https://login.example.test");
        assert!(in_committed_origin(
            committed,
            "https://login.example.test/sign-in?next=1"
        ));
        assert!(!in_committed_origin(
            committed,
            "https://evil.example.test/sign-in"
        ));
        assert!(!in_committed_origin(
            committed,
            "https://login.example.test:8443/"
        ));
        assert!(!in_committed_origin(None, "https://login.example.test/"));
        assert!(!in_committed_origin(Some("null"), "data:text/html,hi"));
    }

    #[test]
    fn snapshots_crop_from_the_right_and_scale_to_at_most_800_px() {
        assert_eq!(snapshot_size(0, 600, 0), None);
        assert_eq!(snapshot_size(1600, 0, 0), None);
        assert_eq!(snapshot_size(1600, 1000, 0), Some((1600, 800, 500)));
        assert_eq!(snapshot_size(1000, 500, 50), Some((500, 500, 500)));
        assert_eq!(snapshot_size(400, 3000, 0), Some((400, 400, 800)));
        assert_eq!(snapshot_size(100, 50, 255), Some((1, 1, 50)));
        // Crop is capped at 99 percent: one percent of the page stays visible.
        assert_eq!(snapshot_size(1000, 500, 255), Some((10, 10, 500)));
        assert_eq!(snapshot_size(1, 1, 99), Some((1, 1, 1)));
    }

    #[test]
    fn middle_click_and_ctrl_click_open_links_in_the_background() {
        let shift = wpe_platform::Modifiers::KEYBOARD_SHIFT.bits();
        assert!(opens_in_background(2, 0));
        assert!(opens_in_background(1, CONTROL_MASK));
        assert!(opens_in_background(1, CONTROL_MASK | shift));
        assert!(!opens_in_background(1, 0));
        assert!(!opens_in_background(1, shift));
        assert!(!opens_in_background(3, 0));
    }

    #[test]
    fn conditional_passkey_is_bound_to_the_selected_query_document_and_request() {
        let context = glib::MainContext::new();
        let _guard = context.acquire().unwrap();
        let binding = LoginBinding {
            origin: "https://example.com".into(),
            document: "doc".into(),
        };
        let mut operation = fixture_login_operation(&context, binding.clone(), None);
        operation.inline = Some(InlineLogin {
            document: binding.document.clone(),
            username_only: true,
            one_time_code: false,
            conditional_id: Some("first".into()),
            address_request: None,
        });
        let message: BoundPasskeyMessage = serde_json::from_value(serde_json::json!({
            "type":"passkey", "document_id":"doc", "id":"second", "conditional":true,
            "page":{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw"}
        })).unwrap();
        let PasskeyMessage::Passkey {
            id,
            page,
            conditional: true,
        } = message.message
        else {
            panic!("expected conditional get")
        };
        let mut state = ViewPasskeys::default();
        state.logins = Some(operation);
        state.conditional = Some(WaitingPasskey {
            id,
            page: *page,
            respond: Box::new(|_| {}),
        });
        assert!(state.take_conditional(7, &binding).is_none());
        state.conditional.as_mut().unwrap().id = "first".into();
        assert!(state.take_conditional(8, &binding).is_none());
        let mut stale = binding.clone();
        stale.document = "other".into();
        assert!(state.take_conditional(7, &stale).is_none());
        assert!(state.take_conditional(7, &binding).is_some());
        assert!(state.take_conditional(7, &binding).is_none());
    }

    #[test]
    fn passkey_slots_limit_and_release() {
        let first = PasskeySlot::acquire().unwrap();
        let second = PasskeySlot::acquire().unwrap();
        assert!(PasskeySlot::acquire().is_none());
        drop(first);
        let third = PasskeySlot::acquire().unwrap();
        assert!(PasskeySlot::acquire().is_none());
        drop(second);
        drop(third);
        assert!(PasskeySlot::acquire().is_some());
    }

    fn fixture_login_operation(
        context: &glib::MainContext,
        binding: LoginBinding,
        ticket: Option<enpass::SecretString>,
    ) -> LoginOperation {
        LoginOperation {
            query: 7,
            binding,
            inline: None,
            choices: Some(LoginChoices {
                accounts: vec![enpass::LoginAccount {
                    id: "fixture-id".into(),
                    title: "Fixture".into(),
                    username: "fixture-user".into(),
                    has_password: true,
                    has_code: false,
                }],
                ticket,
            }),
            task: context.spawn_local(async {}),
        }
    }

    #[test]
    fn picker_ticket_is_consumed_once_for_the_listed_account_and_bound_document() {
        let context = glib::MainContext::new();
        let _guard = context.acquire().unwrap();
        let binding = LoginBinding {
            origin: "https://example.com".into(),
            document: "document-1".into(),
        };
        let ticket = serde_json::from_str(r#""synthetic-ticket""#).unwrap();
        let mut operation = fixture_login_operation(&context, binding.clone(), Some(ticket));
        let different_origin = LoginBinding {
            origin: "https://other.example".into(),
            ..binding.clone()
        };
        let replacement_document = LoginBinding {
            document: "document-2".into(),
            ..binding.clone()
        };
        assert!(
            operation
                .take_selection(7, &different_origin, "fixture-id")
                .is_none()
        );
        assert!(
            operation
                .take_selection(7, &replacement_document, "fixture-id")
                .is_none()
        );
        assert!(
            operation
                .take_selection(8, &binding, "fixture-id")
                .is_none()
        );
        assert!(
            operation
                .take_selection(7, &binding, "unlisted-account")
                .is_none()
        );
        let (account, ticket) = operation.take_selection(7, &binding, "fixture-id").unwrap();
        assert_eq!(account.username, "fixture-user");
        assert_eq!(ticket.unwrap().as_str(), "synthetic-ticket");
        assert!(
            operation
                .take_selection(7, &binding, "fixture-id")
                .is_none()
        );
        operation.task.abort();
    }

    #[test]
    fn cancel_login_operation_discards_metadata_and_ticket() {
        let context = glib::MainContext::new();
        let _guard = context.acquire().unwrap();
        let binding = LoginBinding {
            origin: "https://example.com".into(),
            document: "document-1".into(),
        };
        let ticket = serde_json::from_str(r#""synthetic-ticket""#).unwrap();
        let mut state = ViewPasskeys::default();
        state.logins = Some(fixture_login_operation(&context, binding, Some(ticket)));
        state.cancel_logins();
        assert!(state.logins.is_none());
    }

    #[test]
    fn tab_snapshot_sampling_skips_cropped_columns_and_row_padding() {
        // A 4x4 BGRA image with 4 padding bytes per row; every pixel is unique.
        let layout = FaviconLayout {
            width: 4,
            height: 4,
            stride: 20,
            row_bytes: 16,
        };
        let mut source = Vec::new();
        for y in 0..4_u8 {
            for x in 0..4_u8 {
                source.extend_from_slice(&[x, y, 100 + 10 * y + x, 255]);
            }
            source.extend_from_slice(&[99; 4]);
        }
        // Keep the left half (visible width 2) and halve the height.
        let rgba = sample_snapshot(&layout, &source, (2, 2, 2));
        assert_eq!(
            rgba,
            [
                100, 0, 0, 255, 101, 0, 1, 255, 120, 2, 0, 255, 121, 2, 1, 255
            ]
        );
        // Downscale the full width to two columns.
        let rgba = sample_snapshot(&layout, &source, (4, 2, 1));
        assert_eq!(rgba, [100, 0, 0, 255, 102, 0, 2, 255]);
    }

    #[test]
    fn favicon_layout_rejects_negative_sizes_short_strides_and_short_buffers() {
        let error = |result: Result<FaviconLayout, String>| result.err().unwrap();
        assert_eq!(
            error(FaviconLayout::new(-1, 2, 8)),
            "favicon width: number too small to fit in target type"
        );
        assert_eq!(
            error(FaviconLayout::new(2, -1, 8)),
            "favicon height: number too small to fit in target type"
        );
        assert_eq!(
            error(FaviconLayout::new(2, 2, 7)),
            "favicon stride is shorter than its pixel row"
        );
        let exact = FaviconLayout::new(2, 3, 8).unwrap();
        assert_eq!((exact.width, exact.height, exact.row_bytes), (2, 3, 8));
        assert_eq!(exact.ensure_covers(24), Ok(()));
        assert_eq!(
            exact.ensure_covers(23),
            Err("favicon pixel bytes are shorter than its stride and height".into())
        );
        let padded = FaviconLayout::new(2, 3, 12).unwrap();
        assert_eq!(padded.ensure_covers(36), Ok(()));
        assert!(padded.ensure_covers(35).is_err());
    }

    #[test]
    fn favicon_png_unpremultiplies_and_skips_row_padding() {
        let layout = FaviconLayout {
            width: 2,
            height: 2,
            stride: 12,
            row_bytes: 8,
        };
        let source = [
            8, 16, 112, 128, 3, 5, 7, 255, 99, 99, 99, 99, 17, 20, 21, 0, 0, 0, 255, 255, 99, 99,
            99, 99,
        ];
        let rgba = bgra_to_rgba(&layout, &source);
        let png = encode_rgba_png(layout.width, layout.height, &rgba).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(
            &decoded[..info.buffer_size()],
            &[223, 32, 16, 128, 7, 5, 3, 255, 0, 0, 0, 0, 255, 0, 0, 255]
        );
    }
}
