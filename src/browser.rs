//! The browser window: Sidebery-style sidebar (panels, pinned tabs, tab
//! tree), URL bar, search bar, settings panel and the page.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
#[cfg(feature = "history")]
use std::time::SystemTime;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::Button;

mod appearance;
#[cfg(feature = "bookmarks")]
mod bookmark_menu;
#[cfg(not(feature = "bookmarks"))]
#[path = "browser/bookmark_menu_disabled.rs"]
mod bookmark_menu;
#[cfg(feature = "bookmarks")]
mod bookmarks_panel;
mod certificates_page;
mod cli_target;
mod closed_panel;
mod commands;
mod config_page;
mod controls;
mod copy_tabs;
mod downloads;
mod find_bar;
mod history_actions;
#[cfg(feature = "history")]
mod history_panel;
#[cfg(not(feature = "history"))]
#[path = "browser/history_panel_disabled.rs"]
mod history_panel;
mod html_references;
mod login_start;
mod logins;
mod media_permission;
mod mouse;
mod panel_commands;
mod panel_manager;
#[cfg(feature = "panels")]
mod panel_nav;
#[cfg(not(feature = "panels"))]
#[path = "browser/panel_nav_disabled.rs"]
mod panel_nav;
mod passkey_chooser;
mod previous_session;
mod private_windows;
mod script_dialog;
mod shortcut_table;
mod sidebar;
mod sidebar_notices;
mod sidebar_search;
#[cfg(any(feature = "panels", feature = "history", feature = "bookmarks"))]
mod sidebar_transfer;
#[cfg(feature = "history")]
mod site_icons;
mod sticky_tabs;
pub(crate) mod style;
mod tab_adornments;
mod tab_close;
mod tab_drag;
mod tab_engine;
mod tab_group;
mod tab_idle_sleep;
mod tab_lifecycle;
mod tab_media;
mod tab_menu;
mod tab_preview;
mod tab_reload;
mod tab_shortcuts;
mod tab_updates;
mod tab_visibility;
mod toolbar;
mod window_picker;
mod windows;

use crate::Profile;
use crate::browser_app::{self, StartWindow};
use crate::closed_tabs::ClosedTabs;
use crate::containers::{ContainerId, Containers};
use crate::engine::{Command, Engine, Event, TabId};
#[cfg(feature = "history")]
use crate::history::History;
use crate::page::Page;
use crate::prefs::Prefs;
use crate::prefs::appearance::{COLOR_SCHEME, HIGHLIGHT, INTERFACE_SIZE};
use crate::settings::TabSettings;
use crate::tabs::{self, PanelId, Placement, Row, TabSelection, TabTree, Zone};
#[cfg(feature = "bookmarks")]
pub(crate) use bookmarks_panel::BookmarkStore;
#[cfg(feature = "bookmarks")]
use bookmarks_panel::BookmarksPanel;
use config_page::{ConfigEvent, ConfigPage};
use find_bar::FindBar;
#[cfg(feature = "history")]
use history_panel::HistoryPanel;
use logins::Logins;
pub use logins::NativeLoginSelection;
#[cfg(feature = "panels")]
use panel_manager::{PanelPopup, PanelSettings, is_panel_settings_url};
#[cfg(feature = "panels")]
use panel_nav::NavPopups;
use sidebar::{DraggedTab, DropMarker};
use sidebar_search::SidebarSearch;
use tab_close::PendingClose;
use tab_drag::DragHover;
use tab_group::GroupDraft;
use tab_lifecycle::ViewLifecycle;
use tab_menu::{GROUP_URL, TabMenu, TitleEdit};
use toolbar::{Toolbar, ToolbarEvent};
use windows::WindowControls;

actions!(
    browser,
    [
        NewTab,
        NewWindow,
        NewPrivateWindow,
        QuitBrowser,
        ToggleSearch,
        FindInPage,
        FindNext,
        FindPrevious,
        HideOverlays,
        FocusAddress,
        #[cfg(feature = "bookmarks")]
        BookmarkCurrent,
        GoBack,
        GoForward,
        Reload,
        ReloadBypassCache,
        PrintPage,
        ZoomIn,
        ZoomOut,
        CopyTabUrl,
        CopyTabTitle,
        CopyTabTemplate0,
        CopyTabTemplate1,
        CopyTabTemplate2,
        CopyTabTemplate3,
        CopyTabTemplate4
    ]
);

pub fn bind_keys(prefs: Rc<RefCell<Prefs>>, cx: &mut App) {
    gpui_widgets::input::bind_keys(cx);
    crate::page::bind_keys(cx);
    cx.bind_keys([KeyBinding::new("escape", HideOverlays, None)]);
    shortcut_table::install(prefs, cx);
}

/// The browser's own page, drawn by the browser instead of WebKit.
const CONFIG_URL: &str = "about:config";
const CERTIFICATES_URL: &str = "about:certificates";
const CERTIFICATES_ALIAS_URL: &str = "about:certs";

fn is_certificates_url(url: &str) -> bool {
    matches!(url, CERTIFICATES_URL | CERTIFICATES_ALIAS_URL)
}

fn is_internal_url(url: &str) -> bool {
    #[cfg(feature = "panels")]
    if is_panel_settings_url(url) {
        return true;
    }
    matches!(url, CONFIG_URL | GROUP_URL) || is_certificates_url(url)
}

/// What the sidebar shows for each tab, from the engine's events.
#[derive(Default)]
struct TabState {
    title: SharedString,
    custom_title: Option<SharedString>,
    color: Option<u32>,
    accessed: Option<Instant>,
    background_since: Option<Instant>,
    keep_loaded: bool,
    adornments: tab_adornments::Adornments,
    url: String,
    container: Option<ContainerId>,
    first_request_container: Option<ContainerId>,
    loading: bool,
    page_stopped: bool,
    playing: bool,
    capturing: bool,
    media_permission: Option<crate::engine::media_permission::Request>,
    muted: bool,
    media_paused: bool,
    requested_media_pause: Option<bool>,
    favicon: Option<Arc<Image>>,
    cached_favicon: Option<PathBuf>,
    session_history: Option<String>,
    session_storage: Option<String>,
    retain_favicon_for: Option<String>,
    view: ViewLifecycle,
    can_back: bool,
    can_forward: bool,
    login_eligible: bool,
    /// The Pi session that this tab answers to.
    cli_owner: Option<String>,
    /// The tab whose page opened this one.
    opener: Option<TabId>,
    site_connection: crate::engine::site_connection::SiteConnection,
}

fn same_web_origin(previous: &str, next: &str) -> bool {
    let (Ok(previous), Ok(next)) = (url::Url::parse(previous), url::Url::parse(next)) else {
        return false;
    };
    matches!(previous.scheme(), "http" | "https") && previous.origin() == next.origin()
}

impl TabState {
    fn commit_uri(&mut self, uri: String) -> bool {
        if self.url == uri {
            return false;
        }
        // A history update can change the URL without another icon notification.
        // Keep the displayed icon and its session key together until WebKit replaces them.
        let icon_url = self.retain_favicon_for.as_deref().unwrap_or(&self.url);
        if icon_url != uri && !same_web_origin(icon_url, &uri) {
            self.retain_favicon_for = None;
            self.favicon = None;
            self.cached_favicon = None;
        }
        self.adornments.clear_title_idle();
        self.session_history = None;
        self.url = uri;
        true
    }
}

/// What the sidebar shows below the nav bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarView {
    Tabs,
    #[cfg(feature = "bookmarks")]
    Bookmarks,
    History,
}

struct BrowserControls {
    toolbar: Entity<Toolbar>,
    #[cfg(feature = "history")]
    history_panel: Entity<HistoryPanel>,
    config_page: Entity<ConfigPage>,
    sidebar_search: SidebarSearch,
    find_bar: FindBar,
}

impl BrowserControls {
    fn new(
        #[cfg(feature = "history")] history: &Rc<RefCell<History>>,
        prefs: &Rc<RefCell<Prefs>>,
        window: &mut Window,
        cx: &mut Context<Browser>,
    ) -> Self {
        Self {
            toolbar: cx.new(|cx| {
                Toolbar::new(
                    #[cfg(feature = "history")]
                    history.clone(),
                    prefs.clone(),
                    window,
                    cx,
                )
            }),
            #[cfg(feature = "history")]
            history_panel: cx.new(|_| HistoryPanel::new(history.clone(), prefs.clone())),
            config_page: cx.new(|cx| ConfigPage::new(prefs.clone(), window, cx)),
            sidebar_search: SidebarSearch::new(window, cx),
            find_bar: FindBar::new(window, cx),
        }
    }
}

pub struct Browser {
    engine: Rc<Engine>,
    page: Entity<Page>,
    tree: TabTree,
    selection: TabSelection,
    tab_menu: Option<TabMenu>,
    title_edit: Option<TitleEdit>,
    group_focus: FocusHandle,
    group_draft: Option<GroupDraft>,
    script_dialog: Option<script_dialog::Dialog>,
    passkey_chooser: Option<passkey_chooser::Dialog>,
    pinned_groups: HashMap<(TabId, PanelId), TabId>,
    fold_unloads: HashMap<TabId, Task<()>>,
    idle_sleep: tab_idle_sleep::IdleSleep,
    tab_reload: tab_reload::ReloadQueue,
    tab_updates: tab_updates::TabUpdates,
    closed_tabs: ClosedTabs,
    tabs: HashMap<TabId, TabState>,
    /// Only favicon events from this window's tabs populate this cache.
    #[cfg(feature = "panels")]
    shortcut_icons: HashMap<String, Arc<Image>>,
    active: TabId,
    active_panel: PanelId,
    /// Each panel's last active tab, restored when switching to the panel.
    panel_tabs: HashMap<PanelId, TabId>,
    pending_close: Option<PendingClose>,
    #[cfg(feature = "panels")]
    hidden_panels_open: bool,
    manually_hidden_panels: HashSet<PanelId>,
    #[cfg(feature = "panels")]
    panel_popup: Option<PanelPopup>,
    #[cfg(feature = "panels")]
    panel_settings: PanelSettings,
    #[cfg(feature = "panels")]
    panel_settings_windows: HashMap<WindowId, PanelPopup>,
    #[cfg(feature = "panels")]
    nav_popups: NavPopups,
    /// Where the dragged tab would land, while a drag is over the sidebar.
    drop_marker: Option<DropMarker>,
    row_motion: sidebar::RowMotion,
    sidebar_transfer_drag: bool,
    drag_hover: Option<DragHover>,
    tab_drag: Option<tab_drag::TabDrag>,
    /// Pointer x of the last press in the sidebar: a drag starts there.
    press_x: Pixels,
    commands: commands::CommandState,
    mouse: mouse::SidebarMouse,
    sidebar_view: SidebarView,
    sidebar_pointer_inside: bool,
    deferred_tab_visibility: Option<tab_visibility::DeferredTabVisibility>,
    active_auxiliary: Option<PanelId>,
    sidebar_appearance: appearance::SidebarAppearance,
    tab_hover: tab_preview::TabHover,
    tab_badges: tab_adornments::BadgeRules,
    sidebar_notices: sidebar_notices::SidebarNotices,
    running_downloads: HashSet<u64>,
    prefs: Rc<RefCell<Prefs>>,
    #[cfg(feature = "history")]
    history: Rc<RefCell<History>>,
    containers: Arc<Containers>,
    toolbar: Entity<Toolbar>,
    logins: Logins,
    #[cfg(feature = "bookmarks")]
    bookmarks: BookmarksPanel,
    certificates_page: Option<Entity<certificates_page::CertificatesPage>>,
    #[cfg(feature = "history")]
    history_panel: Entity<HistoryPanel>,
    config_page: Entity<ConfigPage>,
    sidebar_search: SidebarSearch,
    find_bar: FindBar,
    engine_error: Option<String>,
    session_path: PathBuf,
    window_controls: WindowControls,
    private: bool,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    pub fn new(
        engine: Rc<Engine>,
        profile: Profile,
        #[cfg(feature = "bookmarks")] bookmarks: Entity<BookmarkStore>,
        start: StartWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = profile.prefs;
        #[cfg(feature = "history")]
        let history = profile.history;
        let page = cx.new(|cx| Page::new(engine.clone(), window, cx));
        let BrowserControls {
            toolbar,
            #[cfg(feature = "history")]
            history_panel,
            config_page,
            sidebar_search,
            find_bar,
        } = BrowserControls::new(
            #[cfg(feature = "history")]
            &history,
            &prefs,
            window,
            cx,
        );
        let sidebar_appearance = appearance::SidebarAppearance::read(&prefs.borrow());
        let tab_badges = tab_adornments::BadgeRules::read(&prefs.borrow());
        let active_panel = prefs.borrow().panel_layout().panels()[0].id;
        let mut browser = Self {
            engine,
            page,
            tree: TabTree::new(),
            selection: TabSelection::default(),
            tab_menu: None,
            title_edit: None,
            group_focus: cx.focus_handle(),
            group_draft: None,
            script_dialog: None,
            passkey_chooser: None,
            pinned_groups: HashMap::new(),
            fold_unloads: HashMap::new(),
            idle_sleep: tab_idle_sleep::IdleSleep::default(),
            tab_reload: tab_reload::ReloadQueue::default(),
            tab_updates: tab_updates::TabUpdates::default(),
            closed_tabs: ClosedTabs::default(),
            tabs: HashMap::new(),
            #[cfg(feature = "panels")]
            shortcut_icons: HashMap::new(),
            active: 0,
            active_panel,
            panel_tabs: HashMap::new(),
            pending_close: None,
            #[cfg(feature = "panels")]
            hidden_panels_open: false,
            manually_hidden_panels: HashSet::new(),
            #[cfg(feature = "panels")]
            panel_popup: None,
            #[cfg(feature = "panels")]
            panel_settings: PanelSettings::new(),
            #[cfg(feature = "panels")]
            panel_settings_windows: HashMap::new(),
            #[cfg(feature = "panels")]
            nav_popups: NavPopups::default(),
            drop_marker: None,
            row_motion: sidebar::RowMotion::default(),
            sidebar_transfer_drag: false,
            drag_hover: None,
            tab_drag: None,
            press_x: px(0.),
            commands: commands::CommandState::default(),
            mouse: mouse::SidebarMouse::default(),
            sidebar_view: SidebarView::Tabs,
            sidebar_pointer_inside: false,
            deferred_tab_visibility: None,
            active_auxiliary: None,
            sidebar_appearance,
            tab_hover: tab_preview::TabHover::default(),
            tab_badges,
            sidebar_notices: sidebar_notices::SidebarNotices::default(),
            running_downloads: HashSet::new(),
            prefs,
            #[cfg(feature = "history")]
            history,
            containers: profile.containers,
            toolbar,
            logins: Logins::new(cx),
            #[cfg(feature = "bookmarks")]
            bookmarks: BookmarksPanel::new(bookmarks, cx),
            certificates_page: None,
            #[cfg(feature = "history")]
            history_panel,
            config_page,
            sidebar_search,
            find_bar,
            engine_error: None,
            session_path: profile.session_path,
            window_controls: WindowControls::new(window, cx),
            private: start.is_private(),
            _subscriptions: Vec::new(),
        };
        browser.apply_tree_limit();
        browser.refresh_idle_sleep_pref(cx);
        browser.start_window(start, window, cx);
        browser
    }

    fn subscribe_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._subscriptions = vec![
            self.intercept_sidebar_search_keys(cx),
            cx.observe_window_appearance(window, |this, window, cx| {
                let system = window.appearance();
                this.engine.send(Command::SetWebsiteAppearance(system));
                style::follow_system(system, &this.prefs.borrow(), cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.refresh_locked_logins(cx);
                }
            }),
            cx.subscribe_in(&self.toolbar, window, Self::on_toolbar_event),
            #[cfg(feature = "history")]
            cx.subscribe_in(&self.history_panel, window, Self::on_history_event),
            cx.subscribe_in(&self.config_page, window, Self::on_config_event),
            #[cfg(feature = "bookmarks")]
            cx.observe_in(self.bookmarks.store(), window, |this, _, _, cx| {
                this.sync_shared_bookmarks(cx);
            }),
            cx.subscribe_in(
                &self.sidebar_search.input,
                window,
                Self::on_sidebar_search_input,
            ),
            cx.subscribe_in(self.find_bar.input(), window, Self::on_find_input),
        ];
    }

    pub(crate) fn receive_engine_event(
        &mut self,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(kind) = tab_updates::RowUpdate::from_event(&event) {
            self.queue_tab_metadata(kind, event, window, cx);
            return;
        }
        if let Event::Uri { tab, .. }
        | Event::Loading {
            tab,
            loading: false,
        } = &event
        {
            self.flush_tab_metadata(Some(*tab), window, cx);
        }
        self.dispatch_engine_event(event, window, cx);
        cx.notify();
    }

    fn dispatch_engine_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_retired_view_event(&event) {
            return;
        }
        match event {
            Event::Title { tab, title } => self.update_title(tab, title, cx),
            Event::Uri { tab, uri } if !self.is_internal_tab(tab) => {
                if self.tabs.get(&tab).is_some_and(|state| state.is_osso()) {
                    self.engine.send(Command::RestoreOssoZoom(tab));
                }
                self.update_uri(tab, uri, window, cx)
            }
            Event::Uri { .. } => {}
            Event::SiteConnection { tab, connection } => {
                self.update_tab(tab, |state| state.site_connection = connection);
                self.sync_site_connection(tab, cx);
            }
            Event::PageStopped { tab } => {
                self.update_tab(tab, |state| {
                    state.media_permission = None;
                    state.loading = false;
                });
                self.set_page_stopped(tab, true, cx);
                self.skip_retired_reload(tab, window, cx);
                self.sync_toolbar(tab, window, cx);
            }
            Event::PageStarted { tab } => {
                self.update_tab(tab, |state| state.media_permission = None);
                self.set_page_stopped(tab, false, cx);
            }
            Event::Loading { tab, loading } => {
                if loading {
                    self.close_find_bar_of(tab, window, cx);
                }
                if loading && self.page_menu_is_for(tab) {
                    self.close_tab_menu(cx);
                    self.focus_content(window, cx);
                }
                self.update_loading(tab, loading, window, cx);
            }
            Event::Audio {
                tab,
                playing,
                muted,
            } => self.update_audio(tab, playing, muted, cx),
            Event::MediaCapture { tab, capturing } => {
                self.update_tab(tab, |state| state.capturing = capturing);
                self.refresh_idle_sleep_tabs([tab], cx);
            }
            Event::MediaPlayback {
                tab,
                requested,
                result,
            } => self.finish_tab_playback(tab, requested, result),
            Event::Favicon { tab, uri, png } => self.update_favicon(tab, uri, png, cx),
            Event::SessionHistory { tab, url, history } => {
                self.update_session_history(tab, &url, history, cx);
            }
            Event::SessionStorage { tab, json } => self.update_session_storage(tab, json, cx),
            #[cfg(any(feature = "bookmarks", feature = "history"))]
            Event::BookmarkIcon { url, png } => self.receive_cached_favicon(url, png, cx),
            Event::TabSnapshot {
                tab,
                request,
                pixels,
            } => self.receive_tab_snapshot(tab, request, pixels),
            Event::Opened {
                tab,
                opener,
                background_url,
            } => self.adopt_tab(tab, opener, background_url, window, cx),
            Event::CliClicked {
                tab,
                first_opened,
                reply,
            } => drop(reply.send(self.cli_opened_tabs(tab, first_opened))),
            #[cfg(feature = "containers")]
            Event::ContainerChanged { tab, container } => {
                self.update_session_container(tab, container, cx);
                #[cfg(feature = "panels")]
                self.route_tab_to_panel(tab, window, cx);
            }
            Event::CloseRequested(tab) => self.close_tab(tab, window, cx),
            Event::Download {
                id, name, progress, ..
            } => self.update_download(id, name, progress, cx),
            Event::BlankTabDownloaded(tab) => self.close_download_tab(tab, window, cx),
            // A page in the background must not open a dialog.
            Event::PrintRequested(tab) if tab == self.active => {
                self.engine.send(Command::Print(tab));
            }
            Event::PrintRequested(_) => {}
            Event::Found { tab, matches } => self.show_find_result(tab, matches, cx),
            Event::PrintFailed { reason, .. } => self.show_print_failure(reason, cx),
            Event::ControlledViewClosing(tab) => self.retire_controlled_tab(tab, window, cx),
            Event::Navigation {
                tab,
                can_back,
                can_forward,
            } => self.update_navigation(tab, can_back, can_forward, window, cx),
            Event::PageContextMenu {
                tab,
                invocation,
                position,
                rows,
            } => {
                self.open_page_context_menu(tab, invocation, position, rows, window, cx);
            }
            Event::OssoContextMenu { tab } => self.open_osso_page_menu(tab, window, cx),
            Event::ScriptDialog { tab, request } => {
                self.update_script_dialog(tab, request, window, cx);
            }
            Event::MediaPermission { tab, request } => {
                self.ask_media_permission(tab, request, cx);
            }
            Event::PasskeyChooser { tab, request } => {
                self.update_passkey_chooser(tab, request, window, cx);
            }
            Event::PasskeyMissing {
                origin, provider, ..
            } => self.show_missing_passkey(&origin, provider, cx),
            Event::PageCopiedText { tab, text } => {
                if self.active_web_tab() == Some(tab) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            Event::Cursor { tab, cursor } => self.update_page_cursor(tab, cursor, cx),
            Event::LoginEligibility { tab, eligible } => {
                self.update_login_eligibility(tab, eligible, window, cx)
            }
            Event::OpenInlineLogins {
                tab,
                target,
                field_bounds,
            } => self.open_logins(tab, Some((target, field_bounds)), window, cx),
            Event::Logins { tab, query, result } => {
                self.logins.receive_accounts(tab, query, result)
            }
            Event::LoginFillFinished {
                tab,
                query,
                outcome,
            } => self.finish_login_fill(tab, query, outcome, window, cx),
            Event::Closed(tab) => {
                self.dismiss_passkey_chooser_for(tab, window, cx);
                self.forget_closed_tab(tab, window, cx);
            }
            Event::Unloaded(tab) => {
                self.finish_unload(tab);
                self.dismiss_passkey_chooser_for(tab, window, cx);
                self.update_tab(tab, TabState::clear_media_playback);
                self.skip_retired_reload(tab, window, cx);
            }
            Event::Failed(message) => self.engine_error = Some(message),
        }
    }

    fn update_audio(&mut self, tab: TabId, playing: bool, muted: bool, cx: &mut Context<Self>) {
        self.update_tab(tab, |state| {
            state.playing = playing;
            state.muted = muted;
        });
        self.refresh_idle_sleep_tabs([tab], cx);
    }

    fn update_favicon(
        &mut self,
        tab: TabId,
        #[cfg(feature = "panels")] uri: Option<String>,
        #[cfg(not(feature = "panels"))] _uri: Option<String>,
        png: Option<Arc<Vec<u8>>>,
        cx: &mut Context<Self>,
    ) {
        let cached = self.cache_session_icon(tab, png.as_deref().map(Vec::as_slice));
        let image = png.map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())));
        self.update_tab(tab, |state| {
            if image.is_none() && state.retain_favicon_for.is_some() {
                return;
            }
            state.retain_favicon_for = None;
            state.cached_favicon = cached;
            state.favicon = image.clone();
        });
        #[cfg(feature = "panels")]
        if let (Some(uri), Some(image)) = (uri, image) {
            self.remember_shortcut_icon(&uri, image);
        }
        #[cfg(feature = "bookmarks")]
        self.remember_tab_bookmark_icon(tab);
        self.session_changed(cx);
        self.remember_tab_history_icon(tab, cx);
    }

    fn update_page_cursor(&mut self, tab: TabId, cursor: CursorStyle, cx: &mut Context<Self>) {
        self.page
            .update(cx, |page, cx| page.set_cursor(tab, cursor, cx));
    }

    fn forget_closed_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.page.update(cx, |page, _| page.forget_tab(tab, window));
        self.skip_retired_reload(tab, window, cx);
    }

    fn update_loading(
        &mut self,
        tab: TabId,
        loading: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tab(tab, |state| {
            if loading && !state.loading {
                state.clear_media_playback();
            }
            state.loading = loading;
        });
        self.refresh_idle_sleep_tabs([tab], cx);
        self.observe_reload_loading(tab, loading, window, cx);
        if !loading {
            self.record_visit(tab, cx);
        }
        self.sync_toolbar(tab, window, cx);
    }

    fn update_navigation(
        &mut self,
        tab: TabId,
        can_back: bool,
        can_forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tab(tab, |state| {
            state.can_back = can_back;
            state.can_forward = can_forward;
        });
        self.sync_toolbar(tab, window, cx);
    }

    fn update_tab(&mut self, tab: TabId, update: impl FnOnce(&mut TabState)) {
        if let Some(state) = self.tabs.get_mut(&tab) {
            update(state);
        }
    }

    fn update_uri(&mut self, tab: TabId, uri: String, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self
            .tabs
            .get_mut(&tab)
            .is_some_and(|state| state.commit_uri(uri));
        if changed {
            self.refresh_idle_sleep_tabs([tab], cx);
            #[cfg(feature = "panels")]
            self.panel_settings.remove(&tab);
            #[cfg(feature = "panels")]
            self.route_tab_to_panel(tab, window, cx);
            self.notify_matching_badge(tab, cx);
            self.session_changed(cx);
        }
        if tab == self.active {
            self.refresh_certificates_page(cx);
            self.sync_page_coverage(cx);
        }
        self.sync_toolbar(tab, window, cx);
        cx.notify();
    }

    fn update_title(&mut self, tab: TabId, title: String, cx: &mut Context<Self>) {
        let changed = self
            .tabs
            .get(&tab)
            .is_some_and(|state| state.title.as_ref() != title);
        self.update_tab(tab, |state| state.title = title.clone().into());
        if changed {
            self.record_badge_title_update(tab, cx);
            self.session_changed(cx);
        }
        self.record_history_title(tab, &title, cx);
    }

    /// Records a finished page load in the history.
    #[cfg(feature = "history")]
    fn record_visit(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let saved = self.write_history(tab, |history| {
            history.record_visit(&state.url, &state.title, SystemTime::now())
        });
        if saved {
            browser_app::refresh_history(cx);
        }
    }

    /// Agent builds record nothing; WebKit back/forward still works.
    #[cfg(not(feature = "history"))]
    fn record_visit(&mut self, _tab: TabId, _cx: &mut Context<Self>) {}

    /// Writes history for `tab`. Agent-panel tabs keep only WebKit's in-memory back/forward list.
    #[cfg(feature = "history")]
    fn write_history(
        &self,
        tab: TabId,
        write: impl FnOnce(&mut History) -> Result<(), String>,
    ) -> bool {
        if self.private || self.is_agent_tab(tab) || !self.prefs.borrow().bool("history.enabled") {
            return false;
        }
        match write(&mut self.history.borrow_mut()) {
            Ok(()) => true,
            Err(error) => {
                log::error!("history: {error}");
                false
            }
        }
    }

    /// Shows the active tab's URL and navigation state in the toolbar.
    fn sync_toolbar(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if tab != self.active {
            return;
        }
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let (url, loading, back, forward) = (
            state.url.clone(),
            state.loading,
            state.can_back,
            state.can_forward,
        );
        let login_eligible = state.login_eligible && crate::enpass::origin_of(&url).is_some();
        let command_targets = self.additional_address_targets();
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.set_address_targets(command_targets);
            toolbar.set_login_eligible(login_eligible);
            toolbar.set_page(&url, loading, back, forward, window, cx)
        });
        self.sync_site_connection(tab, cx);
        #[cfg(feature = "bookmarks")]
        self.refresh_bookmark_star(cx);
    }

    fn sync_site_connection(&self, tab: TabId, cx: &mut Context<Self>) {
        if tab != self.active {
            return;
        }
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let connection = if is_internal_url(&state.url) {
            crate::engine::site_connection::SiteConnection::Internal
        } else {
            state.site_connection.for_address(&state.url)
        };
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.set_site_connection(tab, connection, cx);
        });
    }

    fn on_toolbar_event(
        &mut self,
        _: &Entity<Toolbar>,
        event: &ToolbarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ToolbarEvent::Navigate(url) => self.navigate_from_address(url.clone(), window, cx),
            ToolbarEvent::QueryAddressCommands => self.refresh_address_targets(cx),
            ToolbarEvent::PanelCommand(command) => self.apply_panel_command(command, window, cx),
            ToolbarEvent::Back => self.go_back(),
            ToolbarEvent::Forward => self.go_forward(),
            ToolbarEvent::Reload => self.reload(),
            ToolbarEvent::Stop => self.engine.send(Command::Stop(self.active)),
            ToolbarEvent::ToggleLogins => self.toggle_logins(window, cx),
            #[cfg(feature = "history")]
            ToolbarEvent::QueryIcons(urls) => {
                self.engine.send(Command::BookmarkIcons(urls.clone()))
            }
            #[cfg(feature = "bookmarks")]
            ToolbarEvent::BookmarkPage => self.bookmark_from_toolbar(window, cx),
            ToolbarEvent::TrustRejectedCertificate { tab, uri, sha256 } if *tab == self.active => {
                self.engine.send(Command::TrustRejectedCertificate {
                    tab: *tab,
                    uri: uri.clone(),
                    sha256: sha256.clone(),
                });
            }
            ToolbarEvent::TrustRejectedCertificate { .. } => {}
        }
    }

    /// A panel without tabs still shows the previous panel's active tab.
    /// Typing an address there opens a tab in the shown panel instead of
    /// navigating a tab the sidebar does not list.
    fn navigate_from_address(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let shows_active_tab = self.sidebar_view != SidebarView::Tabs
            || self.tree.panel(self.active) == Some(self.active_panel);
        if shows_active_tab {
            self.load(url, window, cx);
        } else {
            let placement = self.new_tab_placement();
            self.open_tab(self.active_panel, placement, Some(url), window, cx);
        }
    }

    fn on_config_event(
        &mut self,
        _: &Entity<ConfigPage>,
        event: &ConfigEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match event {
            ConfigEvent::Changed(name) => name,
            ConfigEvent::BackupRestored => return browser_app::refresh_preferences(cx),
            ConfigEvent::ClearFavicons => return self.start_favicon_clear(cx),
            ConfigEvent::OpenCertificateApprovals => {
                return self.load(CERTIFICATES_URL.into(), window, cx);
            }
        };
        self.sidebar_search_pref_changed(name, window, cx);
        match name.as_str() {
            "privacy.tracking_prevention" => self.apply_tracking_prevention(),
            "tabs.badge" | "tabs.badge_rules" => {
                self.tab_badges = tab_adornments::BadgeRules::read(&self.prefs.borrow())
            }
            "tabs.unread_mark" if !self.prefs.borrow().bool(name) => {
                self.tabs
                    .values_mut()
                    .for_each(|tab| tab.adornments.unread = false);
            }
            "session.restore" => self.session_changed(cx),
            HIGHLIGHT => style::apply_highlight(&self.prefs.borrow(), cx),
            COLOR_SCHEME => style::apply_color_scheme(&self.prefs.borrow(), cx),
            INTERFACE_SIZE => style::apply_interface_size(&self.prefs.borrow(), cx),
            _ => (),
        }
        browser_app::refresh_preferences(cx);
        cx.notify();
    }

    fn apply_tree_limit(&mut self) -> bool {
        let prefs = self.prefs.borrow();
        self.tree.set_flat(!prefs.bool("tabs.tree"));
        let depth = if cfg!(feature = "panels") {
            TabSettings(&prefs).depth_limit()
        } else {
            Some(0)
        };
        self.tree.set_depth_limit(depth)
    }

    fn apply_tracking_prevention(&self) {
        let enabled = self.prefs.borrow().bool("privacy.tracking_prevention");
        self.engine.send(Command::SetTrackingPrevention(enabled));
    }

    fn new_tab_placement(&self) -> Placement {
        self.new_tab_placement_in(self.active_panel)
    }

    fn new_tab_placement_in(&self, panel: PanelId) -> Placement {
        TabSettings(&self.prefs.borrow()).new_tab(&self.tree, panel, self.active, false)
    }

    fn open_new_tab_button(
        &mut self,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.active_panel;
        let placement = self.new_tab_button_placement();
        match url {
            Some(url) => self.open_tab(panel, placement, Some(url), window, cx),
            None => self.open_empty_tab_at(panel, placement, window, cx),
        }
    }

    fn new_tab_button_placement(&self) -> Placement {
        TabSettings(&self.prefs.borrow()).new_tab(&self.tree, self.active_panel, self.active, true)
    }

    /// Creates the tab's page surface and records it in the tree.
    fn add_tab(
        &mut self,
        id: TabId,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::presenter::WaylandObject> {
        let surface = self.create_tab_surface(id, window, cx)?;
        self.tree.insert(id, panel, placement);
        let prefs = self.prefs.borrow();
        if prefs.bool("tabs.auto_expand_on_new") {
            self.tree
                .reveal_ancestors(id, TabSettings(&prefs).expansion());
        }
        self.tabs.insert(
            id,
            TabState {
                title: "New Tab".into(),
                background_since: Some(Instant::now()),
                ..TabState::default()
            },
        );
        drop(prefs);
        self.refresh_idle_sleep_tabs([id], cx);
        self.session_changed(cx);
        Some(surface)
    }

    fn create_tab_surface(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::presenter::WaylandObject> {
        match self.page.update(cx, |page, _| page.add_tab(id, window)) {
            Ok(surface) => Some(surface),
            Err(error) => {
                self.engine_error = Some(format!("tab surface: {error:#}"));
                cx.notify();
                None
            }
        }
    }

    #[cfg(feature = "panels")]
    pub(crate) fn open_desktop_link(
        &mut self,
        url: &url::Url,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!self.private, "desktop links require a regular window");
        let agent = self.agent_panel();
        let panel = std::iter::once(self.active_panel)
            .chain(self.panel_ids())
            .find(|panel| Some(*panel) != agent)
            .ok_or_else(|| anyhow::anyhow!("no ordinary tab panel"))?;
        let id = self
            .create_web_tab(panel, Placement::PanelEnd, window, cx)
            .ok_or_else(|| anyhow::anyhow!("could not open a desktop tab"))?;
        self.select_panel(panel, window, cx);
        self.select_tab(id, window, cx);
        self.scroll_to_new_tab(id);
        self.load(url.to_string(), window, cx);
        window.activate_window();
        Ok(())
    }

    fn open_tab(
        &mut self,
        panel: PanelId,
        placement: Placement,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.create_web_tab(panel, placement, window, cx) else {
            return;
        };
        self.select_tab(id, window, cx);
        self.scroll_to_new_tab(id);
        match url {
            Some(url) => self.load(url, window, cx),
            None => self
                .toolbar
                .update(cx, |toolbar, cx| toolbar.focus_address(window, cx)),
        }
    }

    fn create_web_tab(
        &mut self,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let container = self.panel_default_container(panel);
        self.create_web_tab_in(panel, placement, container, window, cx)
    }

    fn create_web_tab_in(
        &mut self,
        panel: PanelId,
        placement: Placement,
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let id = self.engine.allocate_tab_id();
        let surface = self.add_tab(id, panel, placement, window, cx)?;
        #[cfg(feature = "containers")]
        let container = container.filter(|_| !self.private);
        #[cfg(not(feature = "containers"))]
        let container = {
            let _ = container;
            None::<ContainerId>
        };
        self.update_tab(id, |state| state.container = container.clone());
        self.queue_view_open(id, container, surface);
        self.mark_background_tab_opened(id);
        Some(id)
    }

    /// Attach the surface for a tab opened by a page, without stealing focus for a background open.
    fn adopt_tab(
        &mut self,
        id: TabId,
        opener: TabId,
        background_url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (panel, placement) = TabSettings(&self.prefs.borrow()).page_opened(
            &self.tree,
            self.active_panel,
            self.active,
            opener,
        );
        let placement = self.group_pinned_opener(opener, panel, placement, window, cx);
        let Some(surface) = self.add_tab(id, panel, placement, window, cx) else {
            return;
        };
        // Outside the Agent panel the new tab is an ordinary tab, with desktop dialogs.
        let cli_owner = self
            .tabs
            .get(&opener)
            .filter(|_| self.is_agent_tab(id))
            .and_then(|tab| tab.cli_owner.clone());
        let owned = cli_owner.is_some();
        let is_osso = self.tabs.get(&opener).is_some_and(TabState::is_osso);
        self.update_tab(id, |tab| {
            tab.opener = Some(opener);
            tab.cli_owner = cli_owner;
            if is_osso {
                tab.view = ViewLifecycle::Osso;
            }
        });
        self.engine.send(Command::Attach {
            window: self.window_controls.id,
            tab: id,
            surface,
        });
        if owned {
            self.engine.send(Command::EnableAgentDialogs(id));
        }
        if let Some(url) = background_url {
            let destination = self.background_link_container(opener, panel);
            self.update_tab(id, |state| state.first_request_container = destination);
            self.load_tab_url(id, &url, window, cx);
            self.mark_background_tab_opened(id);
        } else {
            self.select_tab(id, window, cx);
        }
        self.scroll_to_new_tab(id);
    }

    fn background_link_container(&self, opener: TabId, panel: PanelId) -> Option<ContainerId> {
        #[cfg(not(feature = "containers"))]
        {
            let _ = (opener, panel);
            None
        }
        #[cfg(feature = "containers")]
        {
            let opener_in_default = self.tabs.get(&opener)?.container.is_none();
            let deferred = self.prefs.borrow().bool("tabs.reopen_new_tab_in_container");
            if !opener_in_default || !deferred {
                return None;
            }
            self.panel_default_container(panel)
        }
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        self.open_empty_tab_at(self.active_panel, self.new_tab_placement(), window, cx);
    }

    fn open_empty_tab_at(
        &mut self,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "containers")]
        let destination = self
            .prefs
            .borrow()
            .bool("tabs.reopen_new_tab_in_container")
            .then(|| self.panel_default_container(panel))
            .flatten();
        #[cfg(not(feature = "containers"))]
        let destination = None::<ContainerId>;
        let Some(container) = destination else {
            self.open_tab(panel, placement, None, window, cx);
            return;
        };
        if let Some(tab) = self.create_web_tab_in(panel, placement, None, window, cx) {
            self.update_tab(tab, |state| state.first_request_container = Some(container));
            self.select_tab(tab, window, cx);
            self.scroll_to_new_tab(tab);
            self.focus_address(&FocusAddress, window, cx);
        }
    }

    fn focus_address(&mut self, _: &FocusAddress, window: &mut Window, cx: &mut Context<Self>) {
        if self.script_dialog.is_some() {
            return;
        }
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.focus_address(window, cx));
    }

    fn go_back(&self) {
        self.engine.send(Command::Back(self.active));
    }

    fn go_forward(&self) {
        self.engine.send(Command::Forward(self.active));
    }

    fn reload(&self) {
        self.engine.send(Command::Reload(self.active));
    }

    /// Settings button: opens about:config in a new tab.
    fn open_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placement = self.new_tab_placement();
        let url = Some(CONFIG_URL.to_owned());
        self.open_tab(self.active_panel, placement, url, window, cx);
    }

    #[cfg(feature = "panels")]
    fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_sidebar_view(SidebarView::History, window, cx);
    }

    #[cfg(feature = "panels")]
    fn toggle_sidebar_view(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = if self.sidebar_destination().view() == view {
            SidebarView::Tabs
        } else {
            view
        };
        self.active_auxiliary = None;
        self.show_sidebar_view(target, window, cx);
    }

    fn show_sidebar_view(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(feature = "history"))]
        let view = if view == SidebarView::History {
            SidebarView::Tabs
        } else {
            view
        };
        let from = self.sidebar_destination();
        if self.sidebar_view == SidebarView::Tabs && view != SidebarView::Tabs {
            self.remember_tab_panel_before_auxiliary();
        }
        #[cfg(feature = "panels")]
        {
            self.nav_popups = NavPopups::default();
        }
        #[cfg(feature = "bookmarks")]
        self.clear_bookmark_subpanel();
        self.sidebar_view = view;
        self.sidebar_panel_changed(from, window, cx);
        #[cfg(feature = "bookmarks")]
        if view == SidebarView::Bookmarks {
            self.ensure_bookmarks_loaded(cx);
            self.request_bookmark_icons();
        }
        cx.notify();
    }

    fn select_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_tab_hover();
        let previous = self.active;
        let switched = previous != id;
        let menu_closed = self.close_tab_menu(cx);
        self.title_edit = None;
        self.wake_tab(id, window, cx);
        let now = Instant::now();
        self.update_tab(id, |state| {
            state.accessed = Some(now);
            state.adornments.mark_read();
        });
        if switched {
            self.script_dialog = None;
            self.passkey_chooser = None;
            self.close_logins(cx);
            self.close_find_bar(window, cx);
            self.update_tree_activation(id, cx);
        }
        self.remember_activation(id);
        self.active = id;
        self.refresh_certificates_page(cx);
        self.update_activated_tab_visibility(id, cx);
        let covered = self.covers_page_surface(id);
        self.page
            .update(cx, |page, cx| page.activate(id, covered, cx));
        self.switch_idle_sleep_tabs(previous, id, now, cx);
        if switched || menu_closed {
            self.focus_content(window, cx);
        }
        self.sync_toolbar(id, window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn refresh_certificates_page(&mut self, cx: &mut Context<Self>) {
        if is_certificates_url(self.active_url())
            && !self.private
            && !crate::automation::Profile::is_enabled()
        {
            let page = self
                .certificates_page
                .get_or_insert_with(|| cx.new(certificates_page::CertificatesPage::new));
            page.update(cx, |page, cx| page.refresh(cx));
        }
    }

    fn update_tree_activation(&mut self, id: TabId, cx: &mut Context<Self>) {
        let previous = self.folded_before_policy_change();
        let prefs = self.prefs.borrow();
        let expand = prefs.bool("tabs.auto_expand") && !cx.has_active_drag();
        let expansion = TabSettings(&prefs).expansion();
        drop(prefs);
        self.tree.activate(id, self.active, expansion, expand);
        self.schedule_changed_folds(previous, cx);
    }

    fn is_internal_tab(&self, id: TabId) -> bool {
        self.tabs.get(&id).is_some_and(|t| is_internal_url(&t.url))
    }

    fn is_page_stopped(&self, id: TabId) -> bool {
        self.tabs.get(&id).is_some_and(|tab| tab.page_stopped)
    }

    fn covers_page_surface(&self, id: TabId) -> bool {
        self.is_internal_tab(id) || self.is_page_stopped(id)
    }

    fn sync_page_coverage(&self, cx: &mut Context<Self>) {
        let covered = self.covers_page_surface(self.active);
        self.page.update(cx, |page, _| page.set_covered(covered));
    }

    fn set_page_stopped(&mut self, id: TabId, stopped: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.page_stopped == stopped {
            return;
        }
        tab.page_stopped = stopped;
        self.refresh_idle_sleep_tabs([id], cx);
        if id == self.active {
            self.sync_page_coverage(cx);
        }
    }

    /// Shows a panel and activates its last active tab (Sidebery
    /// `activateLastTabOnPanelSwitching`).
    fn select_panel(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        if panel != self.active_panel {
            return;
        }
        let from = self.sidebar_destination();
        self.selection.clear();
        self.remember_panel(panel);
        self.clear_tab_hover();
        self.active_panel = panel;
        #[cfg(feature = "panels")]
        {
            self.nav_popups = NavPopups::default();
        }
        #[cfg(feature = "bookmarks")]
        self.clear_bookmark_subpanel();
        self.sidebar_view = SidebarView::Tabs;
        self.sidebar_panel_changed(from, window, cx);
        if let Some(tab) = self.panel_resume_tab(panel) {
            self.select_tab(tab, window, cx);
        }
        self.session_changed(cx);
        cx.notify();
    }

    fn panel_resume_tab(&self, panel: PanelId) -> Option<TabId> {
        let prefs = self.prefs.borrow();
        if !prefs.bool("tabs.activate_last_on_panel_switch") {
            return None;
        }
        let loaded_only = prefs.bool("tabs.activate_last_on_panel_switch_loaded_only");
        let last = self.panel_tabs.get(&panel).copied();
        self.tree
            .resume_tab(panel, last, |id| !loaded_only || !self.is_unloaded(id))
    }

    fn toggle_fold(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.tree.is_folded(id) {
            let expansion = TabSettings(&self.prefs.borrow()).expansion();
            self.tree.expand(id, expansion);
            self.fold_unloads.remove(&id);
        } else {
            self.tree.fold(id);
            self.schedule_fold_unload(id, cx);
        }
        self.session_changed(cx);
        cx.notify();
    }

    fn toggle_mute(&mut self, id: TabId, cx: &mut Context<Self>) {
        if let Some(state) = self.tabs.get(&id) {
            self.set_tab_muted(id, !state.muted, cx);
        }
    }

    fn set_tab_muted(&mut self, id: TabId, muted: bool, cx: &mut Context<Self>) {
        self.update_tab(id, |state| state.muted = muted);
        if !self.is_unloaded(id) {
            self.engine.send(Command::SetMuted { tab: id, muted });
        }
        cx.notify();
    }

    /// Moves a tab branch to the configured edge of a panel, preserving containers.
    #[cfg(feature = "panels")]
    fn move_tab_to_panel(
        &mut self,
        id: TabId,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_marker = None;
        self.clear_drag_hover();
        self.hidden_panels_open = false;
        let start = self.prefs.borrow().str("tabs.dnd_tab_to_panel_position") == "start";
        self.tree.move_to_panel(id, panel, start);
        self.finish_tab_move(id, window, cx);
    }

    fn finish_tab_move(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_idle_sleep_tabs([id], cx);
        if self.tree.branch(id).contains(&self.active) {
            self.update_moved_tab_visibility(self.active, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    /// Drops a dragged tab at the current marker.
    fn drop_tab(&mut self, dragged: &DraggedTab, window: &mut Window, cx: &mut Context<Self>) {
        let marker = self.drop_marker.take();
        self.clear_drag_hover();
        let roots = dragged.roots();
        if let Some(DropMarker::Pinned(slot)) = marker {
            self.tree.pin_at(roots, slot);
        } else {
            let rows = self.tree.rows(self.active_panel);
            if let Some(target) = self.marker_drop_for(marker, &rows) {
                self.drop_branches_at_row(roots, target, window, cx);
            }
        }
        for &id in roots {
            self.finish_tab_move(id, window, cx);
        }
    }

    fn set_drop_marker(&mut self, marker: Option<DropMarker>, cx: &mut Context<Self>) {
        if self.drop_marker != marker {
            self.drop_marker = marker;
            cx.notify();
        }
    }

    /// Where a drop at the current marker would put a tab.
    fn marker_drop(&self, rows: &[Row]) -> Option<tabs::Drop> {
        self.marker_drop_for(self.drop_marker, rows)
    }

    fn marker_drop_for(&self, marker: Option<DropMarker>, rows: &[Row]) -> Option<tabs::Drop> {
        match marker? {
            DropMarker::Row {
                target,
                zone,
                level_offset,
            } => {
                let row = rows.iter().position(|row| row.id == target)?;
                Some(tabs::drop_target(rows, row, zone, level_offset))
            }
            DropMarker::End { level_offset } if !rows.is_empty() => Some(tabs::drop_target(
                rows,
                rows.len() - 1,
                Zone::After,
                level_offset,
            )),
            DropMarker::End { .. } => Some(tabs::Drop {
                panel: self.active_panel,
                parent: None,
                before: None,
            }),
            DropMarker::Pinned(_) => None,
        }
    }

    /// Loads `url` in the active tab; about:config is drawn by the browser.
    fn load(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_logins(cx);
        self.load_tab_url(self.active, &url, window, cx);
        self.focus_content(window, cx);
    }

    fn focus_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_url() {
            CONFIG_URL => self
                .config_page
                .update(cx, |config, cx| config.focus(window, cx)),
            url if url == GROUP_URL || is_certificates_url(url) => {
                self.group_focus.focus(window, cx)
            }
            #[cfg(feature = "panels")]
            url if is_panel_settings_url(url) => {
                self.ensure_panel_settings_form(window, cx);
                self.focus_panel_settings(window, cx);
            }
            _ => self.page.update(cx, |page, cx| page.focus(window, cx)),
        }
    }

    fn active_url(&self) -> &str {
        self.tabs
            .get(&self.active)
            .map_or("", |tab| tab.url.as_str())
    }

    /// Escape closes an open panel and gives the keyboard back to the page;
    /// otherwise it goes on to the page.
    fn hide_overlays(&mut self, _: &HideOverlays, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismiss_passkey_chooser(window, cx) {
            return;
        }
        if self.script_dialog.is_some() {
            self.finish_script_dialog(false, window, cx);
            return;
        }
        if self.cancel_group_config(window, cx) || self.cancel_tab_close(cx) {
            return;
        }
        #[cfg(feature = "panels")]
        if self.close_panel_popup(window, cx) || self.close_nav_popups(window, cx) {
            return;
        }
        if self.close_window_picker(window, cx) {
            return;
        }
        #[cfg(feature = "bookmarks")]
        if self.close_bookmark_popup(window, cx) {
            return;
        }
        let is_inline = self.logins.is_inline();
        if self.close_logins(cx) {
            if is_inline {
                self.focus_content(window, cx);
            } else {
                self.toolbar
                    .update(cx, |toolbar, cx| toolbar.focus_login_key(window, cx));
            }
            return;
        }
        if self.sidebar_destination().view() == SidebarView::History
            && self.dismiss_history_menu(cx)
        {
            return;
        }
        if self.dismiss_tab_interaction(window, cx) {
            return;
        }
        #[cfg(feature = "panels")]
        if self.hidden_panels_open {
            self.hidden_panels_open = false;
            self.focus_content(window, cx);
            cx.notify();
            return;
        }
        if self.close_find_bar(window, cx) {
            return;
        }
        if self.sidebar_search_has_query(cx) {
            self.clear_sidebar_search(window, cx);
        } else {
            cx.propagate();
        }
    }

    fn dismiss_tab_interaction(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let menu_closed = self.close_tab_menu(cx);
        let edit_canceled = self.title_edit.take().is_some();
        let selection_cleared = self.selection.clear();
        if menu_closed || edit_canceled {
            self.focus_content(window, cx);
        }
        let changed = menu_closed || edit_canceled || selection_cleared;
        if changed {
            cx.notify();
        }
        changed
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.clear_finished_drag(cx);
        let appearance = appearance::SidebarAppearance::read(&self.prefs.borrow());
        self.resize_tab_rows(&appearance);
        self.sidebar_appearance = appearance;
        self.advance_row_motion(window);
        self.sync_window(window);
        self.place_config_page(window, cx);
        let root = h_flex()
            .id("browser")
            .key_context("Browser")
            .on_action(cx.listener(Self::run_shortcut))
            .map(|root| mouse::register_window(root, cx))
            .on_drag_move(cx.listener(|this, event, _, cx| this.track_tab_drag(event, cx)))
            .child(tab_drag::capture_tear_off(cx))
            .on_modifiers_changed(
                cx.listener(|this, _, window, cx| this.update_drag_modifiers(window, cx)),
            )
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::new_window_action))
            .on_action(cx.listener(Self::new_private_window_action))
            .on_action(cx.listener(|_, _: &QuitBrowser, _, cx| cx.quit()))
            .on_action(cx.listener(Self::toggle_sidebar_search))
            .on_action(cx.listener(Self::open_find_bar))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::hide_overlays))
            .on_action(cx.listener(Self::focus_address));
        #[cfg(feature = "bookmarks")]
        let root = root.on_action(cx.listener(Self::bookmark_current_action));
        let root = root
            .on_action(cx.listener(|this, _: &GoBack, _, _| this.go_back()))
            .on_action(cx.listener(|this, _: &GoForward, _, _| this.go_forward()))
            .on_action(cx.listener(|this, _: &Reload, _, _| this.reload()))
            .on_action(cx.listener(|this, _: &ReloadBypassCache, _, _| {
                this.engine.send(Command::ReloadBypassCache(this.active));
            }))
            .on_action(cx.listener(|this, _: &PrintPage, _, _| {
                this.engine.send(Command::Print(this.active));
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, _| {
                this.engine.send(Command::Zoom(this.active, 1.2))
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, _| {
                this.engine.send(Command::Zoom(this.active, 1.0 / 1.2))
            }))
            .map(|root| tab_shortcuts::register(root, cx))
            .map(|root| self.register_copy_actions(root, cx))
            .size_full()
            .bg(style::frame_bg())
            .text_color(cx.theme().foreground)
            .when(self.commands.sidebar_open, |root| {
                root.child(self.render_sidebar(window, cx))
            })
            .child(self.render_page_column(cx))
            .children(self.render_tab_hover(window, cx))
            .children(self.render_logins(cx));
        #[cfg(feature = "bookmarks")]
        let root = root.children(self.render_bookmark_popup(window, cx));
        root.children(self.render_tab_menu(window, cx))
            .children(self.render_group_config(cx))
            .children(self.render_window_picker(window, cx))
            .children(self.render_script_dialog(window, cx))
            .children(self.render_passkey_chooser(window, cx))
    }
}

impl Browser {
    fn place_config_page(&self, window: &Window, cx: &mut Context<Self>) {
        let sidebar = if self.commands.sidebar_open {
            style::scaled_px(style::SIDEBAR_WIDTH)
        } else {
            px(0.)
        };
        let width =
            (self.active_url() == CONFIG_URL).then(|| window.viewport_size().width - sidebar);
        self.config_page
            .update(cx, |page, cx| page.place(width, cx));
    }

    /// A drag that ended outside every drop target leaves no marker.
    fn clear_finished_drag(&mut self, cx: &Context<Self>) {
        if !cx.has_active_drag() {
            self.sidebar_transfer_drag = false;
            self.tab_drag = None;
            self.drop_marker = None;
            self.clear_drag_hover();
            #[cfg(feature = "bookmarks")]
            self.bookmarks.clear_marker();
        }
    }

    fn render_page_column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let covered = self.covers_page_surface(self.active);
        let content = match self.active_url() {
            CONFIG_URL => self.config_page.clone().into_any_element(),
            url if is_certificates_url(url) => div()
                .track_focus(&self.group_focus)
                .size_full()
                .child(match &self.certificates_page {
                    Some(page) => page.clone().into_any_element(),
                    None => div()
                        .p_4()
                        .child("Open a normal browser window to manage site certificate approvals.")
                        .into_any_element(),
                })
                .into_any_element(),
            GROUP_URL => self.render_group_page(cx).into_any_element(),
            #[cfg(feature = "panels")]
            url if is_panel_settings_url(url) => self.render_panel_settings_page(cx),
            _ if self.is_page_stopped(self.active) => {
                self.render_stopped_page(cx).into_any_element()
            }
            _ => self.page.clone().into_any_element(),
        };
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(self.toolbar.clone())
            .when(!self.commands.sidebar_open, |this| {
                this.children(self.render_page_notices(cx))
            })
            .children(self.render_media_permission(cx))
            .children(self.render_find_bar(cx))
            .when(self.private, |this| {
                this.child(private_windows::private_badge())
            })
            .when_some(self.engine_error.clone(), |this, error| {
                this.child(
                    div()
                        .p_2()
                        .bg(cx.theme().danger)
                        .text_color(cx.theme().danger_foreground)
                        .child(format!("WebKit engine failed: {error}")),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .m(style::scaled_px(style::PAGE_GAP))
                    .relative()
                    .child(
                        div()
                            .size_full()
                            .border(style::scaled_px(style::PAGE_BORDER))
                            .border_color(style::page_border_color())
                            .child(content),
                    )
                    .when(!covered, |this| {
                        this.children(self.page.read(cx).corner_overlay(
                            style::frame_bg(),
                            style::page_border_color(),
                            style::scaled_px(style::PAGE_BORDER),
                        ))
                    }),
            )
    }

    fn render_stopped_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("stopped-page")
            .track_focus(self.page.read(cx).focus_handle())
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(style::frame_bg())
            .text_color(style::frame_fg())
            .child("Page stopped")
            .child(
                Button::new("reload-stopped-page")
                    .label("Reload")
                    .on_click(cx.listener(|this, _, _, _| this.reload())),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gpui_kit::{Image, ImageFormat};

    use super::TabState;

    fn restored(url: &str) -> TabState {
        TabState {
            url: url.into(),
            retain_favicon_for: Some(url.into()),
            favicon: Some(Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new()))),
            cached_favicon: Some(PathBuf::from("/tmp/icon.png")),
            session_history: Some("saved".into()),
            media_paused: true,
            ..TabState::default()
        }
    }

    #[test]
    fn a_new_committed_url_drops_the_previous_pages_state() {
        let mut same = restored("https://a.test/");
        assert!(!same.commit_uri("https://a.test/".into()));
        assert!(same.favicon.is_some() && same.retain_favicon_for.is_some());
        assert!(same.cached_favicon.is_some() && same.session_history.is_some());
        assert!(same.media_paused);

        let mut moved = restored("https://a.test/");
        assert!(moved.commit_uri("https://b.test/".into()));
        assert_eq!(moved.url, "https://b.test/");
        assert!(moved.favicon.is_none() && moved.retain_favicon_for.is_none());
        assert!(moved.cached_favicon.is_none() && moved.session_history.is_none());
        assert!(!moved.media_paused);
    }

    #[test]
    fn favicon_and_cache_key_follow_routes_but_not_other_origins() {
        for destination in [
            "https://a.test:444/",
            "http://a.test/",
            "https://b.test/",
            "about:config",
        ] {
            let mut tab = restored("https://a.test/");
            tab.retain_favicon_for = None;
            let key = tab.cached_favicon.clone();
            assert!(tab.commit_uri("https://a.test/app?tab=1#/home".into()));
            assert_eq!(tab.cached_favicon, key);
            assert!(tab.favicon.is_some());
            assert!(tab.session_history.is_none());
            assert!(tab.commit_uri(destination.into()));
            assert!(tab.favicon.is_none() && tab.cached_favicon.is_none());
        }
    }

    #[test]
    fn a_retained_favicon_waits_for_its_own_url() {
        let mut loading = restored("about:blank");
        loading.retain_favicon_for = Some("https://a.test/".into());
        assert!(loading.commit_uri("https://a.test/".into()));
        assert!(loading.favicon.is_some());
        assert_eq!(
            loading.retain_favicon_for.as_deref(),
            Some("https://a.test/")
        );
    }
}
