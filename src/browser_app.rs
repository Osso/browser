//! Coordinates browser windows, engine events and the shared profile on the UI thread.

use std::collections::BTreeMap;
use std::rc::Rc;

use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::*;

use crate::browser::{BookmarkStore, Browser};
use crate::engine::{Command, Engine, Event, TabId};
use crate::session::WindowSession;
use crate::{Profile, browser_window_options, exit, page};

pub(crate) mod saved_snapshots;
mod session_store;
pub(crate) use session_store::schedule_session_write;

pub(crate) enum StartWindow {
    Blank,
    Empty,
    PrivateBlank,
    PrivateEmpty,
    Restore(WindowSession),
    ShareRestore(WindowSession, crate::shared_restore::Grant),
    RestorePrivate(WindowSession),
}

impl StartWindow {
    pub(crate) fn is_private(&self) -> bool {
        matches!(
            self,
            Self::PrivateBlank | Self::PrivateEmpty | Self::RestorePrivate(_)
        )
    }
}

#[derive(Clone)]
pub(crate) struct BrowserWindow {
    handle: AnyWindowHandle,
    browser: WeakEntity<Browser>,
    private: bool,
}

impl BrowserWindow {
    pub(crate) fn id(&self) -> WindowId {
        self.handle.window_id()
    }

    pub(crate) fn is_private(&self) -> bool {
        self.private
    }

    pub(crate) fn entity(&self) -> Option<Entity<Browser>> {
        self.browser.upgrade()
    }

    pub(crate) fn update<T>(
        &self,
        cx: &mut App,
        update: impl FnOnce(&mut Browser, &mut Window, &mut Context<Browser>) -> T,
    ) -> Result<T> {
        self.handle.update(cx, |_, window, cx| {
            let browser = self.entity().context("browser window was closed")?;
            Ok(browser.update(cx, |browser, cx| update(browser, window, cx)))
        })?
    }
}

struct BrowserApp {
    profile: Profile,
    bookmarks: Entity<BookmarkStore>,
    engine: Option<Rc<Engine>>,
    windows: BTreeMap<u64, BrowserWindow>,
    session_save: Option<Task<()>>,
    snapshot_timer: Option<Task<()>>,
    snapshot_viewer: Option<saved_snapshots::ViewerWindow>,
}

impl Global for BrowserApp {}

pub(crate) fn start(profile: Profile, cx: &mut App) -> Result<()> {
    let saved = session_store::read_windows(&profile);
    let eager_bookmarks = !profile
        .prefs
        .borrow()
        .bool("bookmarks.loadBookmarksOnDemand");
    let bookmarks = cx.new(|_| BookmarkStore::load(eager_bookmarks));
    cx.set_global(BrowserApp {
        profile,
        bookmarks,
        engine: None,
        windows: BTreeMap::new(),
        session_save: None,
        snapshot_timer: None,
        snapshot_viewer: None,
    });
    subscribe_lifecycle(cx);
    open_session(saved, cx)?;
    saved_snapshots::schedule(cx);
    Ok(())
}

fn open_session(saved: Vec<WindowSession>, cx: &mut App) -> Result<()> {
    let request = crate::shared_restore::Grant::from_args(std::env::args())?;
    anyhow::ensure!(
        request.is_none() || !crate::automation::Profile::is_enabled(),
        "cannot share a daily tab in automation mode"
    );
    let shared_window = request
        .as_ref()
        .map(|grant| grant.window_index(&saved))
        .transpose()?;
    let mut grant = request;
    let mut saved = saved
        .into_iter()
        .enumerate()
        .filter(|(_, window)| !window.tabs.is_empty())
        .peekable();
    if saved.peek().is_none() {
        open_browser_window(StartWindow::Blank, cx)?;
    }
    for (index, session) in saved {
        let start = if Some(index) == shared_window {
            StartWindow::ShareRestore(session, grant.take().expect("validated startup grant"))
        } else {
            StartWindow::Restore(session)
        };
        open_browser_window(start, cx)?;
    }
    Ok(())
}

pub(crate) fn open_browser_window(start: StartWindow, cx: &mut App) -> Result<BrowserWindow> {
    let options = browser_window_options(cx);
    let private = start.is_private();
    let (handle, browser) = gpui_kit::open_window(options, cx, |window, cx| {
        let engine = shared_engine(window, cx);
        if private {
            engine.send(Command::OpenPrivateWindow(
                window.window_handle().window_id(),
            ));
        }
        let app = cx.global::<BrowserApp>();
        let profile = app.profile.clone();
        let bookmarks = app.bookmarks.clone();
        cx.new(|cx| Browser::new(engine, profile, bookmarks, start, window, cx))
    })
    .context("open browser window")?;
    let opened = BrowserWindow {
        handle,
        browser: browser.downgrade(),
        private,
    };
    cx.global_mut::<BrowserApp>()
        .windows
        .insert(opened.id().as_u64(), opened.clone());
    cx.refresh_windows();
    Ok(opened)
}

fn shared_engine(window: &Window, cx: &mut App) -> Rc<Engine> {
    if let Some(engine) = &cx.global::<BrowserApp>().engine {
        return engine.clone();
    }
    let display = page::wayland_display(window).unwrap_or_else(|error| exit(&format!("{error:#}")));
    let containers = cx.global::<BrowserApp>().profile.containers.clone();
    let (engine, events) = Engine::start(containers, display);
    let engine = Rc::new(engine);
    let enabled = cx
        .global::<BrowserApp>()
        .profile
        .prefs
        .borrow()
        .bool("privacy.tracking_prevention");
    engine.send(Command::SetTrackingPrevention(enabled));
    cx.global_mut::<BrowserApp>().engine = Some(engine.clone());
    cx.spawn(async move |cx| receive_events(events, cx).await)
        .detach();
    engine
}

pub(crate) fn update_profile_containers(
    containers: std::sync::Arc<crate::containers::Containers>,
    cx: &mut App,
) {
    cx.global_mut::<BrowserApp>().profile.containers = containers;
}

pub(crate) fn windows(cx: &App) -> Vec<BrowserWindow> {
    cx.global::<BrowserApp>()
        .windows
        .values()
        .cloned()
        .collect()
}

fn subscribe_lifecycle(cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        } else {
            cx.refresh_windows();
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        save_before_quit(cx);
        async {}
    })
    .detach();
}

pub(crate) fn snapshot_on_close(cx: &App) -> bool {
    cx.global::<BrowserApp>()
        .windows
        .values()
        .filter(|window| !window.is_private())
        .count()
        == 1
        && session_store::restore_enabled(cx)
}

pub(crate) fn prepare_close(id: WindowId, snapshot: Option<WindowSession>, cx: &mut App) {
    let closed = cx.global_mut::<BrowserApp>().windows.remove(&id.as_u64());
    let Some(closed) = closed else { return };
    if !closed.is_private() {
        if let Some(snapshot) = snapshot {
            session_store::write_windows(vec![snapshot], cx);
        } else {
            session_store::write_open_windows(cx);
        }
    }
    stop_window_views(id, cx);
}

fn stop_window_views(id: WindowId, cx: &App) {
    let engine = cx
        .global::<BrowserApp>()
        .engine
        .as_ref()
        .expect("open window has an engine");
    if let Err(error) = engine.close_window(id) {
        log::error!("close WebKit window {}: {error}", id.as_u64());
    }
}

fn save_before_quit(cx: &mut App) {
    let engine = cx.global::<BrowserApp>().engine.clone();
    if let Some(engine) = &engine {
        engine.exit_if_display_failed();
    }
    session_store::write_open_windows(cx);
    if let Some(engine) = engine {
        engine.shutdown();
    }
}

pub(crate) fn refresh_preferences(cx: &mut App) {
    cx.defer(|cx| {
        for window in windows(cx) {
            let _ = window.update(cx, |browser, _, cx| browser.refresh_preferences(cx));
        }
    });
}

pub(crate) fn update_other_windows(
    source: WindowId,
    cx: &mut App,
    mut update: impl FnMut(&mut Browser, &mut Window, &mut Context<Browser>) + 'static,
) {
    cx.defer(move |cx| {
        for window in windows(cx)
            .into_iter()
            .filter(|window| window.id() != source)
        {
            let _ = window.update(cx, &mut update);
        }
    });
}

pub(crate) fn refresh_history(cx: &mut App) {
    update_history_panels(cx, Browser::refresh_visible_history);
}

pub(crate) fn schedule_history_title_refresh(cx: &mut App) {
    update_history_panels(cx, Browser::schedule_history_title_refresh);
}

fn update_history_panels(cx: &mut App, update: fn(&Browser, &mut Context<Browser>)) {
    cx.defer(move |cx| {
        for window in windows(cx) {
            let _ = window.update(cx, |browser, _, cx| update(browser, cx));
        }
    });
}

async fn receive_events(mut events: UnboundedReceiver<Event>, cx: &mut AsyncApp) {
    while let Some(first) = events.next().await {
        let batch = std::iter::once(first).chain(std::iter::from_fn(|| events.try_recv().ok()));
        cx.update(|cx| {
            let open = windows(cx);
            for event in batch {
                route_event(&open, event, cx);
            }
        });
    }
}

fn route_event(open: &[BrowserWindow], event: Event, cx: &mut App) {
    let target = open.iter().find(|window| {
        window
            .entity()
            .is_some_and(|browser| browser.read(cx).owns_event(&event, cx))
    });
    if let Some(target) = target {
        deliver_event(target, event, cx);
        return;
    }
    match event {
        Event::Opened { tab, .. } => close_orphan(tab, cx),
        Event::BookmarkIcon { url, png } => {
            for window in open {
                deliver_event(
                    window,
                    Event::BookmarkIcon {
                        url: url.clone(),
                        png: png.clone(),
                    },
                    cx,
                );
            }
        }
        Event::Failed(message) => {
            for window in open {
                deliver_event(window, Event::Failed(message.clone()), cx);
            }
        }
        _ => {}
    }
}

fn deliver_event(target: &BrowserWindow, event: Event, cx: &mut App) {
    let _ = target.update(cx, |browser, window, cx| {
        browser.receive_engine_event(event, window, cx)
    });
}

fn close_orphan(tab: TabId, cx: &App) {
    if let Some(engine) = &cx.global::<BrowserApp>().engine {
        engine.send(Command::Close(tab));
    }
}
