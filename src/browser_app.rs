//! Coordinates browser windows, engine events and the shared profile on the UI thread.

use std::collections::BTreeMap;
use std::rc::Rc;

use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::*;

#[cfg(feature = "bookmarks")]
use crate::browser::BookmarkStore;
use crate::browser::Browser;
use crate::engine::{Command, Engine, Event, TabId};
use crate::session::WindowSession;
use crate::{Profile, browser_window_options, exit, page};

pub(crate) mod cli_targets;
mod session_store;
pub(crate) use session_store::{forget_windows, schedule_session_write};

pub(crate) enum StartWindow {
    Blank,
    Empty,
    PrivateBlank,
    PrivateEmpty,
    Restore(WindowSession),
}

impl StartWindow {
    pub(crate) fn is_private(&self) -> bool {
        matches!(self, Self::PrivateBlank | Self::PrivateEmpty)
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
    cli_listener: Option<crate::shared_tab::SharedListener>,
    #[cfg(feature = "panels")]
    process_listener: Option<crate::shared_tab::SharedListener>,
    profile: Profile,
    #[cfg(feature = "bookmarks")]
    bookmarks: Entity<BookmarkStore>,
    engine: Option<Rc<Engine>>,
    windows: BTreeMap<u64, BrowserWindow>,
    session_db: Option<crate::session::SessionDb>,
    session_save: Option<Task<()>>,
}

impl Global for BrowserApp {}

pub(crate) async fn start(profile: Profile, cx: &mut AsyncApp) -> Result<()> {
    let saved = cx.update(|cx| initialize_profile(profile, cx))?;
    open_session(saved, cx).await?;
    if !crate::automation::Profile::is_enabled() {
        #[cfg(feature = "panels")]
        if crate::APP_ID == "browser" {
            cx.update(|cx| match crate::shared_tab::processes::listen(cx) {
                Ok(listener) => cx.global_mut::<BrowserApp>().process_listener = Some(listener),
                Err(error) => log::warn!("process diagnostics unavailable: {error:#}"),
            });
        }
        cx.update(|cx| match cli_targets::listen(cx) {
            Ok(listener) => cx.global_mut::<BrowserApp>().cli_listener = Some(listener),
            Err(error) => log::warn!("browser-cli listener unavailable: {error:#}"),
        });
    }
    Ok(())
}

fn initialize_profile(profile: Profile, cx: &mut App) -> Result<Vec<WindowSession>> {
    let session_db = session_store::open_session(&profile);
    let saved = session_db
        .as_ref()
        .map_or_else(Vec::new, |database| database.windows().to_vec());
    #[cfg(feature = "bookmarks")]
    let eager_bookmarks = !profile
        .prefs
        .borrow()
        .bool("bookmarks.loadBookmarksOnDemand");
    #[cfg(feature = "bookmarks")]
    let bookmarks = cx.new(|_| BookmarkStore::load(eager_bookmarks));
    cx.set_global(BrowserApp {
        cli_listener: None,
        #[cfg(feature = "panels")]
        process_listener: None,
        profile,
        #[cfg(feature = "bookmarks")]
        bookmarks,
        engine: None,
        windows: BTreeMap::new(),
        session_db,
        session_save: None,
    });
    subscribe_lifecycle(cx)?;
    Ok(saved)
}

async fn open_session(saved: Vec<WindowSession>, cx: &mut AsyncApp) -> Result<()> {
    let mut saved = saved
        .into_iter()
        .filter(|window| !window.tabs.is_empty())
        .peekable();
    if saved.peek().is_none() {
        open_browser_window(StartWindow::Blank, cx).await?;
    }
    for session in saved {
        open_browser_window(StartWindow::Restore(session), cx).await?;
    }
    Ok(())
}

pub(crate) async fn open_browser_window(
    start: StartWindow,
    cx: &mut AsyncApp,
) -> Result<BrowserWindow> {
    let private = start.is_private();
    let (handle, browser) = cx
        .update(|cx| {
            gpui_kit::open_window(browser_window_options(cx), cx, move |window, cx| {
                build_browser(start, window, cx)
            })
        })
        .await
        .context("open browser window")?;
    let opened = BrowserWindow {
        handle,
        browser: browser.downgrade(),
        private,
    };
    cx.update(|cx| {
        cx.global_mut::<BrowserApp>()
            .windows
            .insert(opened.id().as_u64(), opened.clone());
        cx.refresh_windows();
    });
    Ok(opened)
}

fn build_browser(start: StartWindow, window: &mut Window, cx: &mut App) -> Entity<Browser> {
    let engine = shared_engine(window, cx);
    engine.send(Command::SetWebsiteAppearance(window.appearance()));
    if start.is_private() {
        engine.send(Command::OpenPrivateWindow(
            window.window_handle().window_id(),
        ));
    }
    let app = cx.global::<BrowserApp>();
    let profile = app.profile.clone();
    #[cfg(feature = "bookmarks")]
    let bookmarks = app.bookmarks.clone();
    cx.new(|cx| {
        Browser::new(
            engine,
            profile,
            #[cfg(feature = "bookmarks")]
            bookmarks,
            start,
            window,
            cx,
        )
    })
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

#[cfg(feature = "containers")]
pub(crate) fn update_profile_containers(
    containers: std::sync::Arc<crate::containers::Containers>,
    cx: &mut App,
) {
    cx.global_mut::<BrowserApp>().profile.containers = containers;
}

pub(crate) fn window_by_id(id: WindowId, cx: &App) -> Result<BrowserWindow> {
    cx.global::<BrowserApp>()
        .windows
        .get(&id.as_u64())
        .cloned()
        .context("source window closed")
}

pub(crate) fn windows(cx: &App) -> Vec<BrowserWindow> {
    cx.global::<BrowserApp>()
        .windows
        .values()
        .cloned()
        .collect()
}

#[cfg(feature = "panels")]
pub(crate) fn request_processes(
    cx: &App,
    reply: std::sync::mpsc::SyncSender<Result<String, String>>,
) -> Result<(), String> {
    let engine = cx
        .global::<BrowserApp>()
        .engine
        .as_ref()
        .ok_or("Browser engine unavailable")?;
    let tabs = windows(cx)
        .into_iter()
        .filter_map(|window| window.entity())
        .flat_map(|entity| entity.read(cx).process_tabs())
        .collect();
    engine.try_send(Command::Processes { tabs, reply })
}

fn subscribe_lifecycle(cx: &mut App) -> Result<()> {
    let mut signals = async_signal::Signals::new([async_signal::Signal::Term])
        .context("register Browser shutdown signal")?;
    cx.spawn(async move |cx| match signals.next().await {
        Some(Ok(_)) => cx.update(|cx| cx.quit()),
        Some(Err(error)) => log::error!("Browser shutdown signal: {error}"),
        None => log::error!("Browser shutdown signal stream closed"),
    })
    .detach();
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
    Ok(())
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
    // Stopping the Agent unit also stops its compositor, so save before checking the display.
    session_store::write_open_windows(cx);
    let engine = cx.global::<BrowserApp>().engine.clone();
    if let Some(engine) = engine {
        engine.exit_if_display_failed();
        engine.shutdown();
    }
}

pub(crate) fn refresh_preferences(cx: &mut App) {
    cx.defer(|cx| {
        for window in windows(cx) {
            let _ = window.update(cx, |browser, window, cx| {
                browser.refresh_preferences(window, cx)
            });
        }
    });
}

#[cfg(any(feature = "panels", feature = "containers"))]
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

#[cfg(feature = "history")]
pub(crate) fn refresh_history(cx: &mut App) {
    update_history_panels(cx, Browser::refresh_visible_history);
}

#[cfg(feature = "history")]
pub(crate) fn schedule_history_title_refresh(cx: &mut App) {
    update_history_panels(cx, Browser::schedule_history_title_refresh);
}

#[cfg(feature = "history")]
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
        // The click closed its own tab.
        Event::CliClicked { reply, .. } => drop(reply.send(Ok(r#"{"opened":[]}"#.into()))),
        #[cfg(any(feature = "bookmarks", feature = "history"))]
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
