//! Retire an inactive WebKit view while keeping the tab and its history.

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::WindowId;
use wpe_platform::ViewExt as _;
use wpe_webkit::{MediaCaptureState, WebView, WebViewExt as _, WebViewSessionState};

use super::session_history::decode_history;
use super::{Command, Engine, EngineState, Event, TabId, report_failure, send_event};
#[cfg(not(feature = "containers"))]
use crate::containers::ContainerId;
#[cfg(feature = "containers")]
use crate::containers::{ContainerId, Containers};
use crate::presenter::WaylandObject;

#[derive(Debug)]
pub struct RestoredView {
    pub window: WindowId,
    pub surface: WaylandObject,
    #[cfg(feature = "containers")]
    pub container: Option<ContainerId>,
    pub history: Option<String>,
    pub session_storage: Option<String>,
}

pub(super) struct UnloadedTab {
    pub(super) window: WindowId,
    pub(super) surface: WaylandObject,
    session: Option<WebViewSessionState>,
    session_storage: Option<String>,
    #[cfg(feature = "containers")]
    pub(super) container: Option<ContainerId>,
    url: Option<String>,
}

impl UnloadedTab {
    /// A tab that an Osso page has opened. WebKit never showed it.
    pub(super) fn opened(window: WindowId, surface: WaylandObject, opener: Option<&Self>) -> Self {
        #[cfg(not(feature = "containers"))]
        let _ = opener;
        Self {
            window,
            surface,
            session: None,
            session_storage: None,
            #[cfg(feature = "containers")]
            container: opener.and_then(|opener| opener.container.clone()),
            url: None,
        }
    }

    #[cfg(feature = "containers")]
    pub(super) fn site(&self) -> Option<(&str, Option<&ContainerId>)> {
        Some((self.url.as_deref()?, self.container.as_ref()))
    }

    #[cfg(not(feature = "containers"))]
    pub(super) fn site(&self) -> Option<(&str, Option<&ContainerId>)> {
        Some((self.url.as_deref()?, None))
    }

    #[cfg(feature = "containers")]
    pub(super) fn change_container(
        &mut self,
        containers: &Containers,
        destination: Option<ContainerId>,
    ) {
        let container = containers.route(self.url.as_deref(), destination);
        if self.container != container {
            self.container = container;
            self.session = None;
            self.session_storage = None;
        }
    }
}

impl Engine {
    /// Only mark rows asleep after WebKit agrees, so the next activation can wake them.
    pub(crate) fn sleep_idle_tabs(
        &self,
        window: WindowId,
        tabs: Vec<TabId>,
    ) -> Result<Vec<TabId>, String> {
        self.call(|reply| Command::SleepIdleTabs {
            window,
            tabs,
            reply,
        })
    }
}

impl EngineState {
    pub(super) fn sleep_idle_tabs(&mut self, window: WindowId, tabs: Vec<TabId>) -> Vec<TabId> {
        tabs.into_iter()
            .filter_map(|id| self.try_sleep_idle_tab(window, id))
            .collect()
    }

    fn try_sleep_idle_tab(&mut self, window: WindowId, id: TabId) -> Option<TabId> {
        if !self.can_sleep_view(window, id) {
            return None;
        }
        if !self.unload(id) {
            return None;
        }
        log::info!("tab {id} auto-slept after background idle timeout");
        Some(id)
    }

    fn can_sleep_view(&self, window: WindowId, id: TabId) -> bool {
        let Some(tab) = self.tabs.get(&id).filter(|tab| tab.window == Some(window)) else {
            return false;
        };
        let view = &tab.web_view;
        let busy = view.is_playing_audio() || captures_media(view);
        !busy && !self.is_active_tab(id)
    }

    pub(super) fn copy_navigation(
        &self,
        from: TabId,
        to: TabId,
        url: &str,
        saved_history: Option<String>,
    ) {
        let state = self
            .tabs
            .get(&from)
            .and_then(|tab| tab.web_view.session_state())
            .or_else(|| {
                let saved = self.unloaded.get(&from)?;
                let has_moved = self.has_osso(from) && saved.url.as_deref() != Some(url);
                saved.session.clone().filter(|_| !has_moved)
            })
            .or_else(|| decode_history(from, saved_history));
        if let Some(target) = self.tabs.get(&to) {
            restore_document(&target.web_view, state, url);
        }
    }

    pub(super) fn unload(&mut self, tab: TabId) -> bool {
        if self.is_active_tab(tab) {
            report_failure(&self.events, format!("cannot unload active tab {tab}"));
            return false;
        }
        self.retire_view(tab)
    }

    /// Ends the WebKit view of a tab and keeps its session for `wake`.
    pub(super) fn retire_view(&mut self, tab: TabId) -> bool {
        let Some(engine_tab) = self.tabs.remove(&tab) else {
            return false;
        };
        let saved = engine_tab
            .window
            .zip(engine_tab.surface)
            .map(|(window, surface)| UnloadedTab {
                window,
                surface,
                session: engine_tab.web_view.session_state(),
                session_storage: engine_tab.session_storage.json(),
                #[cfg(feature = "containers")]
                container: engine_tab.container.clone(),
                url: engine_tab.web_view.uri().map(String::from),
            });
        let finished = self.presenter.borrow_mut().finish_frame(&engine_tab.view);
        if let Some(notify) = finished {
            notify.send();
        }
        engine_tab.view.unmap();
        self.presenter.borrow_mut().remove(&engine_tab.view);
        engine_tab.close();
        let Some(saved) = saved else { return false };
        self.unloaded.insert(tab, saved);
        log::info!("tab {tab} unloaded: retired WebKit view and presenter target");
        send_event(&self.events, Event::Unloaded(tab));
        true
    }

    pub(super) fn wake(
        &mut self,
        tab: TabId,
        url: Option<&str>,
        muted: bool,
        restored: Option<RestoredView>,
    ) {
        let was_osso = self.close_osso(tab);
        let saved = match restored {
            Some(view) => UnloadedTab {
                window: view.window,
                surface: view.surface,
                session: decode_history(tab, view.history),
                session_storage: view.session_storage,
                #[cfg(feature = "containers")]
                container: view.container,
                url: url.map(str::to_owned),
            },
            None => {
                let Some(saved) = self.unloaded.remove(&tab) else {
                    return;
                };
                saved
            }
        };
        #[cfg(feature = "containers")]
        let saved_container = saved.container;
        #[cfg(feature = "containers")]
        let Some(web_view) = self.open_tab(saved.window, tab, saved_container, saved.surface)
        else {
            return;
        };
        #[cfg(not(feature = "containers"))]
        let Some(web_view) = self.open_tab(saved.window, tab, saved.surface) else {
            return;
        };
        web_view.set_is_muted(muted);
        if let Some((json, opened)) = saved.session_storage.zip(self.tabs.get(&tab)) {
            opened.session_storage.restore(tab, &web_view, json);
        }
        if let Some(url) = url {
            // An Osso engine can have left the page that WebKit showed last.
            let has_moved =
                was_osso && saved.session.is_some() && saved.url.as_deref() != Some(url);
            restore_document(&web_view, saved.session, url);
            if has_moved {
                web_view.load_uri(url);
            }
        }
    }
}

pub(super) fn connect_capture_signals(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) {
    let events = events.clone();
    let send_capture = move |view: &WebView| {
        let capturing = captures_media(view);
        send_event(&events, Event::MediaCapture { tab, capturing });
    };
    view.connect_camera_capture_state_notify(send_capture.clone());
    view.connect_microphone_capture_state_notify(send_capture.clone());
    view.connect_display_capture_state_notify(send_capture.clone());
    send_capture(view);
}

fn captures_media(view: &WebView) -> bool {
    [
        view.camera_capture_state(),
        view.microphone_capture_state(),
        view.display_capture_state(),
    ]
    .into_iter()
    .any(|state| state != MediaCaptureState::None)
}

fn restore_document(web_view: &WebView, session: Option<WebViewSessionState>, url: &str) {
    if let Some(session) = session {
        web_view.restore_session_state(&session);
    }
    let current = web_view
        .back_forward_list()
        .and_then(|list| list.current_item());
    if let Some(current) = current {
        web_view.go_to_back_forward_list_item(&current);
    } else {
        // The view may not have committed a navigation, or changed container.
        web_view.load_uri(url);
    }
}

#[cfg(all(test, feature = "containers"))]
mod tests {
    use gpui_kit::WindowId;

    use super::UnloadedTab;
    use crate::containers::Containers;
    use crate::presenter::WaylandObject;

    #[test]
    fn site_rules_override_the_requested_container_of_an_unloaded_tab() {
        let containers = Containers::parse(
            r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["work.test"]
"#,
        )
        .unwrap();
        let unloaded = |url: &str| UnloadedTab {
            window: WindowId::from(1),
            surface: WaylandObject(0),
            session: None,
            session_storage: Some("[]".into()),
            container: Some("old".into()),
            url: Some(url.into()),
        };
        let mut free = unloaded("https://example.test/");
        free.change_container(&containers, Some("old".into()));
        assert!(free.session_storage.is_some());
        free.change_container(&containers, Some("other".into()));
        assert!(free.session_storage.is_none());
        assert_eq!(
            free.site(),
            Some(("https://example.test/", Some(&"other".into())))
        );
        free.change_container(&containers, None);
        assert_eq!(free.site(), Some(("https://example.test/", None)));

        let mut ruled = unloaded("https://mail.work.test/");
        ruled.change_container(&containers, Some("other".into()));
        assert_eq!(
            ruled.site(),
            Some(("https://mail.work.test/", Some(&"work".into())))
        );
    }
}
