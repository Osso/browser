//! Retire an inactive WebKit view while keeping the tab and its history.

use gpui_kit::WindowId;
use wpe_platform::ViewExt as _;
use wpe_webkit::{WebView, WebViewExt as _, WebViewSessionState};

use super::session_history::decode_history;
use super::{EngineState, Event, TabId, report_failure, send_event};
use crate::containers::{ContainerId, Containers};
use crate::presenter::WaylandObject;

#[derive(Debug)]
pub struct RestoredView {
    pub window: WindowId,
    pub surface: WaylandObject,
    pub container: Option<ContainerId>,
    pub history: Option<String>,
}

pub(super) struct UnloadedTab {
    pub(super) window: WindowId,
    pub(super) surface: WaylandObject,
    session: Option<WebViewSessionState>,
    container: Option<ContainerId>,
    url: Option<String>,
}

impl UnloadedTab {
    pub(super) fn site(&self) -> Option<(&str, Option<&ContainerId>)> {
        Some((self.url.as_deref()?, self.container.as_ref()))
    }

    pub(super) fn change_container(
        &mut self,
        containers: &Containers,
        destination: Option<ContainerId>,
    ) {
        let required = self.url.as_deref().and_then(|url| containers.assigned(url));
        let container = required.cloned().or(destination);
        if self.container != container {
            self.container = container;
            self.session = None;
        }
    }
}

impl EngineState {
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
            .or_else(|| self.unloaded.get(&from)?.session.clone())
            .or_else(|| decode_history(from, saved_history));
        if let Some(target) = self.tabs.get(&to) {
            restore_document(&target.web_view, state, url);
        }
    }

    pub(super) fn unload(&mut self, tab: TabId) {
        if self.is_active_tab(tab) {
            report_failure(&self.events, format!("cannot unload active tab {tab}"));
            return;
        }
        let Some(engine_tab) = self.tabs.remove(&tab) else {
            return;
        };
        let saved = engine_tab
            .window
            .zip(engine_tab.surface)
            .map(|(window, surface)| UnloadedTab {
                window,
                surface,
                session: engine_tab.web_view.session_state(),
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
        if let Some(saved) = saved {
            self.unloaded.insert(tab, saved);
            log::info!("tab {tab} unloaded: retired WebKit view and presenter target");
            send_event(&self.events, Event::Unloaded(tab));
        }
    }

    pub(super) fn wake(
        &mut self,
        tab: TabId,
        url: Option<&str>,
        muted: bool,
        restored: Option<RestoredView>,
    ) {
        let saved = match restored {
            Some(view) => UnloadedTab {
                window: view.window,
                surface: view.surface,
                session: decode_history(tab, view.history),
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
        let Some(web_view) = self.open_tab(saved.window, tab, saved.container, saved.surface)
        else {
            return;
        };
        web_view.set_is_muted(muted);
        if let Some(url) = url {
            restore_document(&web_view, saved.session, url);
        }
    }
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
