//! Window-scoped mapping, viewport sizing and live surface transfers.

use std::sync::mpsc;

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::WindowId;
use wayland_client::protocol::wl_surface::WlSurface;
use wpe_platform::{ToplevelExt as _, ViewExt as _};
use wpe_webkit::{SnapshotOptions, SnapshotRegion, WebViewExt as _};

use super::{
    Command, Engine, EngineState, TabId, WaylandObject, encode_rgba_png, unpremultiply,
    validate_favicon_layout,
};

const PREVIEW_MAX_WIDTH: usize = 480;
const PREVIEW_MAX_HEIGHT: usize = 320;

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

    fn call<T>(&self, command: impl FnOnce(mpsc::Sender<T>) -> Command) -> Result<T, String> {
        let (reply, result) = mpsc::channel();
        let sender = self.commands.as_ref().ok_or("WebKit engine stopped")?;
        sender
            .unbounded_send(command(reply))
            .map_err(|_| "WebKit engine stopped")?;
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
                    .and_then(|image| encode_preview(&image))
                {
                    Ok(png) => {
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
        let tabs: Vec<_> = live.chain(unloaded).collect();
        for tab in tabs {
            self.close(tab);
        }
        self.windows.remove(&window);
    }

    pub(super) fn resize(&mut self, window: WindowId, width: i32, height: i32, scale: f64) {
        let layout = self.windows.entry(window).or_default();
        (layout.width, layout.height, layout.scale) = (width.max(1), height.max(1), scale);
        for tab in self.tabs.values().filter(|tab| tab.window == Some(window)) {
            layout.resize_view(&tab.view);
        }
    }

    pub(super) fn activate(&mut self, window: WindowId, tab: TabId) {
        if !self
            .tabs
            .get(&tab)
            .is_some_and(|tab| tab.window == Some(window))
        {
            return;
        }
        let layout = self.windows.entry(window).or_default();
        let previous = layout.active.replace(tab);
        if let Some(previous) = previous.filter(|id| *id != tab) {
            self.unmap_tab(previous);
        }
        self.with_tab(tab, |tab| tab.view.map());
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
        let Some(tab) = self.tabs.get(&tab) else {
            return;
        };
        // A hidden subsurface may never receive its outstanding frame callback.
        let finished = self.presenter.borrow_mut().finish_frame(&tab.view);
        if let Some(notify) = finished {
            notify.send();
        }
        tab.view.unmap();
    }

    pub(super) fn move_tabs(
        &mut self,
        destination: WindowId,
        surfaces: Vec<(TabId, WaylandObject)>,
    ) -> Result<(), String> {
        let targets = surfaces
            .iter()
            .map(|&(tab, surface)| self.resolve_target(tab, surface));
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
        surface: WaylandObject,
    ) -> Result<Option<WlSurface>, String> {
        if self.unloaded.contains_key(&id) {
            return Ok(None);
        }
        let tab = self
            .tabs
            .get(&id)
            .ok_or_else(|| format!("no WebKit tab {id}"))?;
        self.presenter
            .borrow()
            .resolve_move(&tab.view, surface)
            .map(Some)
    }

    fn move_unloaded_tab(&mut self, tab: TabId, window: WindowId, surface: WaylandObject) {
        let saved = self
            .unloaded
            .get_mut(&tab)
            .expect("move validated unloaded tab");
        saved.window = window;
        saved.surface = surface;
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

fn encode_preview(image: &wpe_webkit::Image) -> Result<Vec<u8>, String> {
    let (layout, source) = validate_favicon_layout(image)?;
    let sample = (layout.width as usize)
        .div_ceil(PREVIEW_MAX_WIDTH)
        .max((layout.height as usize).div_ceil(PREVIEW_MAX_HEIGHT))
        .max(1);
    let width = (layout.width as usize).div_ceil(sample);
    let height = (layout.height as usize).div_ceil(sample);
    let mut rgba = Vec::with_capacity(width * height * 4);
    let rows = source
        .chunks_exact(layout.stride)
        .take(layout.height as usize)
        .step_by(sample);
    for row in rows {
        for pixel in row[..layout.row_bytes].chunks_exact(4).step_by(sample) {
            let alpha = pixel[3];
            rgba.extend_from_slice(&[
                unpremultiply(pixel[2], alpha),
                unpremultiply(pixel[1], alpha),
                unpremultiply(pixel[0], alpha),
                alpha,
            ]);
        }
    }
    encode_rgba_png(width as u32, height as u32, &rgba)
}
