//! Window-scoped mapping, viewport sizing and live surface transfers.

use std::sync::mpsc;

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::WindowId;
use wayland_client::protocol::wl_surface::WlSurface;
use wpe_platform::{ToplevelExt as _, ViewExt as _};
use wpe_webkit::{SnapshotOptions, SnapshotRegion, WebViewExt as _};

use super::{Command, Engine, EngineState, TabId, WaylandObject, encode_tab_snapshot};

pub(super) struct WindowLayout {
    pub(super) active: Option<TabId>,
    width: i32,
    height: i32,
    scale: f64,
}

impl Default for WindowLayout {
    fn default() -> Self {
        Self {
            active: None,
            width: 800,
            height: 600,
            scale: 1.0,
        }
    }
}

impl WindowLayout {
    /// The width and height in logical pixels, and the scale.
    pub(super) fn page_size(&self) -> (i32, i32, f64) {
        (self.width, self.height, self.scale)
    }

    pub(super) fn resize_view(&self, view: &wpe_platform::View) {
        if let Some(toplevel) = view.toplevel() {
            toplevel.scale_changed(self.scale);
            toplevel.resize(self.width, self.height);
        }
    }
}

impl Engine {
    /// Wait until no WebKit view can use this window's native surfaces.
    pub(crate) fn close_window(&self, window: WindowId) -> Result<(), String> {
        self.call(|reply| Command::CloseWindow(window, reply))
    }

    /// Keep the source surfaces alive until the presenter has switched targets.
    pub(crate) fn move_tabs(
        &self,
        destination: WindowId,
        surfaces: Vec<(TabId, WaylandObject)>,
    ) -> Result<(), String> {
        self.call(|reply| Command::MoveTabs {
            destination,
            surfaces,
            reply,
        })?
    }

    pub(super) fn call<T>(
        &self,
        command: impl FnOnce(mpsc::Sender<T>) -> Command,
    ) -> Result<T, String> {
        let (reply, result) = mpsc::channel();
        self.try_send(command(reply))?;
        result
            .recv()
            .map_err(|_| "WebKit engine stopped before replying".into())
    }
}

impl EngineState {
    pub(super) fn capture_previews(
        &self,
        tabs: Vec<TabId>,
        reply: UnboundedSender<(TabId, Vec<u8>)>,
    ) {
        for id in tabs {
            let Some(tab) = self.tabs.get(&id) else {
                continue;
            };
            let reply = reply.clone();
            tab.web_view.snapshot(
                SnapshotRegion::Visible,
                SnapshotOptions::NONE,
                gio::Cancellable::NONE,
                move |image| match image
                    .map_err(|error| error.to_string())
                    .and_then(|image| encode_tab_snapshot(&image, 0))
                {
                    Ok((png, _, _)) => {
                        let _ = reply.unbounded_send((id, png));
                    }
                    Err(error) => log::warn!("window preview for tab {id}: {error}"),
                },
            );
        }
    }

    pub(super) fn close_window(&mut self, window: WindowId) {
        let live = self
            .tabs
            .iter()
            .filter(|(_, tab)| tab.window == Some(window))
            .map(|(&id, _)| id);
        let unloaded = self
            .unloaded
            .iter()
            .filter(|(_, tab)| tab.window == window)
            .map(|(&id, _)| id);
        let pending: Vec<_> = self
            .pending
            .borrow()
            .iter()
            .filter_map(|(&id, tab)| (tab.window == Some(window)).then_some(id))
            .collect();
        let tabs: Vec<_> = live.chain(unloaded).chain(pending).collect();
        for tab in tabs {
            self.close(tab);
        }
        self.windows.remove(&window);
        self.sessions.close_private(window);
    }

    pub(super) fn resize(&mut self, window: WindowId, width: i32, height: i32, scale: f64) {
        let layout = self.windows.entry(window).or_default();
        (layout.width, layout.height, layout.scale) = (width.max(1), height.max(1), scale);
        for tab in self.tabs.values().filter(|tab| tab.window == Some(window)) {
            layout.resize_view(&tab.view);
        }
        self.resize_osso(window);
    }

    pub(super) fn activate(&mut self, window: WindowId, tab: TabId) {
        let is_osso = self.has_osso(tab);
        let owner = if is_osso {
            self.unloaded.get(&tab).map(|saved| saved.window)
        } else {
            self.tabs.get(&tab).and_then(|tab| tab.window)
        };
        if owner != Some(window) {
            return;
        }
        let layout = self.windows.entry(window).or_default();
        let previous = layout.active.replace(tab);
        if let Some(previous) = previous.filter(|id| *id != tab) {
            self.unmap_tab(previous);
        }
        if !is_osso {
            self.with_tab(tab, |tab| tab.view.map());
        }
    }

    pub(super) fn is_active_tab(&self, tab: TabId) -> bool {
        let layout = self
            .tabs
            .get(&tab)
            .and_then(|tab| tab.window)
            .and_then(|window| self.windows.get(&window));
        layout.is_some_and(|layout| layout.active == Some(tab))
    }

    pub(super) fn clear_active_tab(&mut self, window: Option<WindowId>, tab: TabId) {
        let Some(layout) = window.and_then(|id| self.windows.get_mut(&id)) else {
            return;
        };
        if layout.active == Some(tab) {
            layout.active = None;
        }
    }

    fn unmap_tab(&self, tab: TabId) {
        let Some(tab) = self.tabs.get(&tab).filter(|tab| !tab.renders_in_background) else {
            return;
        };
        tab.view.unmap();
    }

    pub(super) fn move_tabs(
        &mut self,
        destination: WindowId,
        surfaces: Vec<(TabId, WaylandObject)>,
    ) -> Result<(), String> {
        let targets = surfaces
            .iter()
            .map(|&(tab, surface)| self.resolve_target(tab, destination, surface));
        let targets = targets.collect::<Result<Vec<_>, _>>()?;
        for ((tab, raw), surface) in surfaces.into_iter().zip(targets) {
            match surface {
                Some(surface) => self.retarget_tab(tab, destination, raw, surface),
                None => self.move_unloaded_tab(tab, destination, raw),
            }
        }
        Ok(())
    }

    fn resolve_target(
        &self,
        id: TabId,
        destination: WindowId,
        surface: WaylandObject,
    ) -> Result<Option<WlSurface>, String> {
        if let Some(saved) = self.unloaded.get(&id) {
            self.validate_live_move(Some(saved.window), destination)?;
            return Ok(None);
        }
        let tab = self
            .tabs
            .get(&id)
            .ok_or_else(|| format!("no WebKit tab {id}"))?;
        self.validate_live_move(tab.window, destination)?;
        self.presenter
            .borrow()
            .resolve_move(&tab.view, surface)
            .map(Some)
    }

    fn validate_live_move(
        &self,
        source: Option<WindowId>,
        destination: WindowId,
    ) -> Result<(), String> {
        let source_private = source.is_some_and(|id| self.sessions.private(id).is_some());
        if source_private || self.sessions.private(destination).is_some() {
            return Err("live tabs cannot cross private session boundaries".into());
        }
        Ok(())
    }

    fn move_unloaded_tab(&mut self, tab: TabId, window: WindowId, surface: WaylandObject) {
        let saved = self
            .unloaded
            .get_mut(&tab)
            .expect("move validated unloaded tab");
        let source = std::mem::replace(&mut saved.window, window);
        saved.surface = surface;
        self.clear_active_tab(Some(source), tab);
        self.move_osso_surface(tab, window, surface);
    }

    fn retarget_tab(
        &mut self,
        id: TabId,
        destination: WindowId,
        raw: WaylandObject,
        surface: WlSurface,
    ) {
        let source = self.tabs[&id].window;
        self.clear_active_tab(source, id);
        self.unmap_tab(id);
        let tab = self.tabs.get_mut(&id).expect("move validated this tab");
        if tab.view.has_focus() {
            tab.view.focus_out();
        }
        self.presenter.borrow_mut().retarget(&tab.view, surface);
        tab.window = Some(destination);
        tab.surface = Some(raw);
        self.windows
            .entry(destination)
            .or_default()
            .resize_view(&tab.view);
        log::info!(
            "webkit moved live tab {id} to window {}",
            destination.as_u64()
        );
    }
}
