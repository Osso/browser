//! The page area. Each tab's frames appear on its own native Wayland surface,
//! which GPUI's window composition keeps over this element's bounds; only the
//! active tab's surface is visible. Pointer input over that surface comes
//! from the composition, key and focus input from this element, and both go
//! to the engine.

use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Context as _;
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::*;
use raw_window_handle::{HasDisplayHandle as _, RawDisplayHandle, RawWindowHandle};

use crate::engine::{Command, Engine, TabId};
use crate::input::{self, PageInput};
use crate::presenter::WaylandObject;

pub struct Page {
    engine: Rc<Engine>,
    window: WindowId,
    focus: FocusHandle,
    active: Option<TabId>,
    /// Every open tab's surface, and closed tabs' until the engine lets go.
    surfaces: HashMap<TabId, WindowCompositionSurface>,
    overlay: Option<CompositionSurfaceId>,
    /// Pointer input the composition delivered to a tab's surface.
    pointer: UnboundedSender<(TabId, PlatformInput)>,
    cursors: HashMap<TabId, CursorStyle>,
    /// Whether the pointer is over the active surface. GPUI's hit test stops
    /// at native surfaces, so the page sets the window cursor itself.
    hovered: bool,
    origin: Point<Pixels>,
    sent_size: (u32, u32, f32),
    device_bounds: Bounds<DevicePixels>,
    /// The browser draws an internal or stopped page in place of the active
    /// tab's native surface.
    covered: bool,
    _focus_subscriptions: [Subscription; 2],
}

/// GPUI's Wayland `wl_display`, which the engine presents frames on.
pub fn wayland_display(window: &Window) -> anyhow::Result<WaylandObject> {
    match window.display_handle()?.as_raw() {
        RawDisplayHandle::Wayland(handle) => Ok(WaylandObject(handle.display.as_ptr() as usize)),
        other => anyhow::bail!("the browser needs a Wayland session, not {other:?}"),
    }
}

impl Page {
    pub fn new(engine: Rc<Engine>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let focus_in = cx.on_focus(&focus, window, |page, _, _| page.send_focus(true));
        let focus_out = cx.on_blur(&focus, window, |page, _, _| page.send_focus(false));
        let (pointer, mut pointer_rx) = unbounded();
        cx.spawn_in(window, async move |page, cx| {
            while let Some((tab, event)) = pointer_rx.next().await {
                let delivered =
                    page.update_in(cx, |page, window, cx| page.pointer(tab, event, window, cx));
                if delivered.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            engine,
            window: window.window_handle().window_id(),
            focus,
            active: None,
            surfaces: HashMap::new(),
            overlay: None,
            pointer,
            cursors: HashMap::new(),
            hovered: false,
            origin: Point::default(),
            sent_size: (0, 0, 0.),
            device_bounds: Bounds::default(),
            covered: false,
            _focus_subscriptions: [focus_in, focus_out],
        }
    }

    pub fn corner_overlay(
        &self,
        frame: Rgba,
        border: Rgba,
        border_width: Pixels,
    ) -> Option<impl IntoElement> {
        let overlay = self.overlay?;
        Some(
            canvas(
                move |bounds, window, _| {
                    window
                        .with_composition_surface(overlay, |window| {
                            block_corner_input(window, bounds.origin, border_width);
                        })
                        .expect("page composition overlay exists");
                },
                move |bounds, (), window, _| {
                    window
                        .with_composition_surface(overlay, |window| {
                            paint_corner(window, bounds.origin, border_width, frame, border);
                        })
                        .expect("page composition overlay exists");
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size(px(PAGE_RADIUS)),
        )
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn window_position(&self, x: i32, y: i32) -> Point<Pixels> {
        self.origin + point(px(x as f32), px(y as f32))
    }

    pub fn has_tab_surface(&self, tab: TabId) -> bool {
        self.surfaces.contains_key(&tab)
    }

    /// Creates `tab`'s hidden surface and returns its `wl_surface`.
    pub fn add_tab(&mut self, tab: TabId, window: &mut Window) -> anyhow::Result<WaylandObject> {
        let composition = window.enable_window_composition()?;
        self.overlay = Some(composition.overlay_surface());
        let surface = composition.create_native_surface()?;
        let pointer = self.pointer.clone();
        composition.on_input(surface.id(), move |event| {
            let _ = pointer.unbounded_send((tab, event.clone()));
            DispatchEventResult {
                propagate: false,
                default_prevented: true,
            }
        })?;
        surface.platform_surface()?.set_visible(false)?;
        let wl_surface = wayland_surface(&surface)?;
        self.surfaces.insert(tab, surface);
        Ok(wl_surface)
    }

    pub fn activate(&mut self, tab: TabId, covered: bool, cx: &mut Context<Self>) {
        if let Some(previous) = self.active.filter(|previous| *previous != tab) {
            self.show(previous, false);
        }
        self.covered = covered;
        self.active = Some(tab);
        self.engine.send(Command::Activate(self.window, tab));
        self.show(tab, true);
        cx.notify();
    }

    /// Hides (or shows again) the active tab's surface while the browser
    /// draws an internal or stopped page in its place.
    pub fn set_covered(&mut self, covered: bool) {
        if self.covered == covered {
            return;
        }
        self.covered = covered;
        if let Some(tab) = self.active {
            self.show(tab, !covered);
        }
    }

    /// Hides a closing tab's surface; [`Page::forget_tab`] frees it.
    pub fn remove_tab(&mut self, tab: TabId) {
        self.show(tab, false);
    }

    /// Frees a closed tab's surface once the engine no longer presents to it.
    pub fn forget_tab(&mut self, tab: TabId, window: &mut Window) {
        if self.active == Some(tab) {
            self.active = None;
        }
        self.cursors.remove(&tab);
        let Some(surface) = self.surfaces.remove(&tab) else {
            return;
        };
        let removed = window
            .enable_window_composition()
            .and_then(|composition| composition.remove_surface(surface.id()));
        if let Err(error) = removed {
            log::error!("tab {tab} surface: {error:#}");
        }
    }

    pub fn set_cursor(&mut self, tab: TabId, cursor: CursorStyle, cx: &mut Context<Self>) {
        let previous = self.cursors.insert(tab, cursor);
        if self.active == Some(tab) && previous != Some(cursor) {
            cx.notify();
        }
    }

    fn active_cursor(&self) -> CursorStyle {
        self.active
            .and_then(|tab| self.cursors.get(&tab).copied())
            .unwrap_or_default()
    }

    /// Shows or hides `tab`'s surface; a shown surface covers the page area.
    fn show(&self, tab: TabId, visible: bool) {
        let Some(surface) = self.surfaces.get(&tab) else {
            return;
        };
        let visible = visible && !self.covered;
        let shown = surface.platform_surface().and_then(|platform| {
            platform.set_visible(visible)?;
            if visible {
                // Showing a new slot reapplies the compositor's cached bounds.
                // Write the current page bounds after that, before SurfaceShown.
                platform.set_bounds(self.device_bounds)?;
            }
            wayland_surface(surface)
        });
        match shown {
            // gpui-fast recreates the wl_subsurface each time a surface is
            // shown, and niri applies the new subsurface's position only when
            // the page's own surface commits again, which an unchanged page
            // never does: it then stays at the window origin, over the
            // sidebar and toolbar. Retire when gpui-fast keeps the subsurface
            // across hide/show, or the compositor applies a parent-committed
            // position to a surface that does not commit.
            Ok(surface) => self.engine.send(Command::SurfaceShown { surface, visible }),
            Err(error) => log::error!("tab {tab} surface: {error:#}"),
        }
    }

    fn send_focus(&self, focused: bool) {
        if let Some(tab) = self.active {
            self.engine.send(Command::Focus { tab, focused });
        }
    }

    fn send_input(&self, input: PageInput) {
        if let Some(tab) = self.active {
            self.engine.send(Command::Input { tab, input });
        }
    }

    /// Tells the engine the page area's size, and moves the active surface
    /// over it, when either changes.
    fn layout(&mut self, bounds: Bounds<Pixels>, scale: f32) {
        self.origin = bounds.origin;
        let mut device_bounds = bounds.to_device_pixels(scale);
        let origin = device_bounds.origin;
        let (width, surface_width) = align_page_axis(origin.x, device_bounds.size.width, scale);
        let (height, surface_height) = align_page_axis(origin.y, device_bounds.size.height, scale);
        device_bounds.size = size(surface_width, surface_height);
        let size = (width, height, scale);
        if self.sent_size != size {
            self.sent_size = size;
            self.engine.send(Command::Resize {
                window: self.window,
                width: size.0,
                height: size.1,
                scale: f64::from(scale),
            });
        }
        if self.device_bounds != device_bounds {
            self.device_bounds = device_bounds;
            if let Some(tab) = self.active {
                self.show(tab, true);
            }
        }
    }

    /// Pointer input from the composition. A press keeps the pointer on the
    /// surface until release, so drags report outside the page too.
    fn pointer(
        &mut self,
        tab: TabId,
        event: PlatformInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(tab) || self.covered {
            return;
        }
        let hovered = !matches!(event, PlatformInput::MouseExited(_));
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
        if matches!(event, PlatformInput::MouseDown(_)) {
            self.focus.focus(window, cx);
        }
        let (width, height, _) = self.sent_size;
        let viewport = size(px(width as f32), px(height as f32));
        if let Some(input) = input::pointer_input(&event, self.origin, viewport) {
            self.send_input(input);
        }
    }

    fn forward_key(&self, keystroke: &Keystroke, pressed: bool, cx: &mut Context<Self>) {
        let Some(keyval) = input::keyval(keystroke) else {
            return;
        };
        let input = PageInput::Key {
            pressed,
            keyval,
            keycode: 0,
            modifiers: input::modifier_bits(&keystroke.modifiers, None),
        };
        match route_key(keystroke, pressed) {
            KeyRoute::Paste => self.forward_paste_key(input, cx),
            KeyRoute::Copy => {
                if let Some(tab) = self.active.filter(|_| !self.covered) {
                    self.engine.send(Command::CopyKey { tab, input });
                }
            }
            KeyRoute::Page => self.send_input(input),
        }
        cx.stop_propagation();
    }

    fn forward_paste_key(&self, input: PageInput, cx: &mut Context<Self>) {
        let Some(tab) = self.active.filter(|_| !self.covered) else {
            return;
        };
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        self.engine.send(Command::PasteKey { tab, input, text });
    }
}

#[derive(Debug, PartialEq)]
enum KeyRoute {
    Paste,
    Copy,
    Page,
}

/// Only key presses of clipboard chords go through the clipboard bridges;
/// their releases reach the page like any other key.
fn route_key(keystroke: &Keystroke, pressed: bool) -> KeyRoute {
    if !pressed {
        KeyRoute::Page
    } else if is_paste_shortcut(keystroke) {
        KeyRoute::Paste
    } else if is_copy_shortcut(keystroke) {
        KeyRoute::Copy
    } else {
        KeyRoute::Page
    }
}

fn is_paste_shortcut(keystroke: &Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    if modifiers.alt || modifiers.platform {
        return false;
    }
    if modifiers.control {
        return keystroke.key.eq_ignore_ascii_case("v");
    }
    modifiers.shift && keystroke.key == "insert"
}

fn is_copy_shortcut(keystroke: &Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    if modifiers.alt || modifiers.platform {
        return false;
    }
    let key = keystroke.key.to_ascii_lowercase();
    if modifiers.control && !modifiers.shift {
        return matches!(key.as_str(), "c" | "x" | "insert");
    }
    modifiers.shift && !modifiers.control && key == "delete"
}

/// gpui-fast rounds device bounds back to whole logical Wayland coordinates.
/// Niri rounds both physical edges, but WebKit truncates the scaled length.
/// A one-pixel shortfall makes the compositor filter the entire page.
fn align_page_axis(origin: DevicePixels, extent: DevicePixels, scale: f32) -> (u32, DevicePixels) {
    let start = (origin.0 as f32 / scale).round();
    let length = (extent.0 as f32 / scale).round().max(1.);
    let screen_pixels = |span: f32| ((start + span) * scale).round() - (start * scale).round();
    let target = screen_pixels(length);
    if (length * scale).floor() == target {
        return (length as u32, extent);
    }

    let larger = length + 1.;
    let buffer = (larger * scale).floor();
    if buffer == target {
        return (larger as u32, extent);
    }
    // WebKit can skip a device size (599 -> 648, 600 -> 650 at 13/12).
    // Move only the far edge when the next viewport also fits exactly.
    if buffer == screen_pixels(larger) {
        return (larger as u32, DevicePixels((larger * scale).round() as i32));
    }
    (length as u32, extent)
}

/// Firefox's page arc fits a 14 physical pixel radius at 13/12 scale.
const PAGE_RADIUS: f32 = 13.0;

/// Paint only the corner outside the native content's inner arc, then mask
/// the outer arc with the frame colour. Deferred menus paint after this layer.
fn paint_corner(
    window: &mut Window,
    origin: Point<Pixels>,
    width: Pixels,
    frame: Rgba,
    border: Rgba,
) {
    for (inset, color) in [(width, border), (px(0.), frame)] {
        let mut path = PathBuilder::fill();
        let radius = px(PAGE_RADIUS);
        let arc_radius = radius - inset;
        path.move_to(origin);
        path.line_to(origin + point(radius, px(0.)));
        path.line_to(origin + point(radius, inset));
        path.arc_to(
            point(arc_radius, arc_radius),
            px(0.),
            false,
            false,
            origin + point(inset, radius),
        );
        path.line_to(origin + point(px(0.), radius));
        path.close();
        window.paint_path(path.build().expect("valid page corner arc"), color);
    }
}

/// The Wayland input region consists of integer logical rectangles. Classify
/// each pixel by its centre so the corner blocks only the masked pixels.
fn corner_input_width(radius: f32, row: u32) -> u32 {
    let dy = radius - (row as f32 + 0.5);
    let edge = radius - (radius * radius - dy * dy).sqrt();
    (edge + 0.5).floor() as u32
}

fn block_corner_input(window: &mut Window, origin: Point<Pixels>, border_width: Pixels) {
    let radius = PAGE_RADIUS - f32::from(border_width);
    let inner = origin + point(border_width, border_width);
    for row in 0..radius.ceil() as u32 {
        let width = corner_input_width(radius, row);
        if width > 0 {
            window.insert_hitbox(
                Bounds::new(
                    inner + point(px(0.), px(row as f32)),
                    size(px(width as f32), px(1.)),
                ),
                HitboxBehavior::BlockMouse,
            );
        }
    }
}

const KEY_CONTEXT: &str = "Page";

/// The window root binds Tab to its own controls. While the page has the focus, Tab belongs to it.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(
        ["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction {}, Some(KEY_CONTEXT))),
    );
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity();
        div()
            .id("page")
            .size_full()
            .bg(gpui_kit::white())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                page.forward_key(&event.keystroke, true, cx);
            }))
            .on_key_up(cx.listener(|page, event: &KeyUpEvent, _, cx| {
                page.forward_key(&event.keystroke, false, cx);
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        page.update(cx, |page, _| page.layout(bounds, scale));
                        page
                    },
                    |_, page, window, cx| {
                        let page = page.read(cx);
                        if page.hovered {
                            window.set_window_cursor_style(page.active_cursor());
                        }
                    },
                )
                .size_full(),
            )
    }
}

fn wayland_surface(surface: &WindowCompositionSurface) -> anyhow::Result<WaylandObject> {
    let handle = surface
        .platform_surface()?
        .platform_handle()?
        .downcast::<RawWindowHandle>()
        .ok()
        .context("native surface handle is not a RawWindowHandle")?;
    let RawWindowHandle::Wayland(handle) = *handle else {
        anyhow::bail!("native surface is not a Wayland surface");
    };
    Ok(WaylandObject(handle.surface.as_ptr() as usize))
}

#[cfg(test)]
mod tests {
    use super::{
        KeyRoute, align_page_axis, corner_input_width, is_copy_shortcut, is_paste_shortcut,
        route_key,
    };
    use gpui_kit::{DevicePixels, Keystroke, Modifiers};

    #[test]
    fn fractional_page_matches_both_rounded_surface_edges() {
        let scale = 13. / 12.;
        let align =
            |origin, extent| align_page_axis(DevicePixels(origin), DevicePixels(extent), scale);
        // The same width lands on a different span at another origin.
        assert_eq!(align(299, 971), (897, DevicePixels(971)));
        assert_eq!(align(60, 971), (896, DevicePixels(971)));
        assert_eq!(align(299, 3130), (2890, DevicePixels(3130)));
        assert_eq!(align(60, 649), (600, DevicePixels(650)));
        assert_eq!(align(299, 979), (904, DevicePixels(979)));
    }

    #[test]
    fn integer_output_keeps_the_page_bounds() {
        assert_eq!(
            align_page_axis(DevicePixels(200), DevicePixels(964), 2.),
            (482, DevicePixels(964))
        );
    }

    #[test]
    fn only_native_paste_chords_request_clipboard_content() {
        for chord in ["ctrl-v", "ctrl-V", "ctrl-shift-v", "shift-insert"] {
            assert!(
                is_paste_shortcut(&Keystroke::parse(chord).unwrap()),
                "{chord}"
            );
        }
        for chord in [
            "v",
            "ctrl-c",
            "alt-v",
            "ctrl-alt-v",
            "ctrl-super-v",
            "ctrl-insert",
            "insert",
        ] {
            assert!(
                !is_paste_shortcut(&Keystroke::parse(chord).unwrap()),
                "{chord}"
            );
        }
    }

    #[test]
    fn only_native_copy_cut_chords_arm_the_copy_bridge() {
        for chord in ["ctrl-c", "ctrl-x", "ctrl-insert", "shift-delete"] {
            assert!(
                is_copy_shortcut(&Keystroke::parse(chord).unwrap()),
                "{chord}"
            );
        }
        for chord in [
            "c",
            "ctrl-v",
            "ctrl-shift-c",
            "ctrl-alt-c",
            "ctrl-super-c",
            "ctrl-shift-delete",
            "delete",
            "shift-insert",
        ] {
            assert!(
                !is_copy_shortcut(&Keystroke::parse(chord).unwrap()),
                "{chord}"
            );
        }
    }

    #[test]
    fn only_presses_of_clipboard_chords_use_the_clipboard_bridges() {
        let route =
            |chord: &'static str, pressed| route_key(&Keystroke::parse(chord).unwrap(), pressed);
        assert_eq!(route("ctrl-v", true), KeyRoute::Paste);
        assert_eq!(route("shift-delete", true), KeyRoute::Copy);
        assert_eq!(route("a", true), KeyRoute::Page);
        for chord in ["ctrl-v", "shift-insert", "ctrl-c", "ctrl-x"] {
            assert_eq!(route(chord, false), KeyRoute::Page, "{chord}");
        }
    }

    #[test]
    fn uppercase_keys_without_shift_still_copy_and_paste() {
        // For example with Caps Lock: Ctrl is held and the key is uppercase.
        let control = |key: &str| Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: key.into(),
            key_char: None,
        };
        assert!(is_copy_shortcut(&control("C")));
        assert!(is_copy_shortcut(&control("X")));
        assert!(is_paste_shortcut(&control("V")));
    }

    #[test]
    fn corner_input_blocks_only_pixels_outside_the_inner_arc() {
        let radius = 15.;
        for row in 0..15 {
            let width = corner_input_width(radius, row);
            for column in 0..15 {
                let dx = radius - (column as f32 + 0.5);
                let dy = radius - (row as f32 + 0.5);
                assert_eq!(column < width, dx.hypot(dy) > radius, "{column},{row}");
            }
        }
    }
}
