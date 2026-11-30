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

use crate::engine::{Command, Engine, PageCursor, TabId};
use crate::input::{self, PageInput};
use crate::presenter::WaylandObject;

pub struct Page {
    engine: Rc<Engine>,
    focus: FocusHandle,
    active: Option<TabId>,
    /// Every open tab's surface, and closed tabs' until the engine lets go.
    surfaces: HashMap<TabId, WindowCompositionSurface>,
    /// Pointer input the composition delivered to a tab's surface.
    pointer: UnboundedSender<(TabId, PlatformInput)>,
    cursor: CursorStyle,
    /// Whether the pointer is over the active surface. GPUI's hit test stops
    /// at native surfaces, so the page sets the window cursor itself.
    hovered: bool,
    origin: Point<Pixels>,
    sent_size: Option<(u32, u32, f32)>,
    device_bounds: Bounds<DevicePixels>,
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
            focus,
            active: None,
            surfaces: HashMap::new(),
            pointer,
            cursor: CursorStyle::Arrow,
            hovered: false,
            origin: Point::default(),
            sent_size: None,
            device_bounds: Bounds::default(),
            _focus_subscriptions: [focus_in, focus_out],
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Creates `tab`'s hidden surface and returns its `wl_surface`.
    pub fn add_tab(&mut self, tab: TabId, window: &mut Window) -> anyhow::Result<WaylandObject> {
        let composition = window.enable_window_composition()?;
        let surface = composition.create_native_surface()?;
        let pointer = self.pointer.clone();
        composition.on_input(surface.id(), move |event| {
            let _ = pointer.unbounded_send((tab, event.clone()));
            DispatchEventResult {
                propagate: false,
                default_prevented: true,
            }
        })?;
        let platform = surface.platform_surface()?;
        platform.set_visible(false)?;
        let handle = platform
            .platform_handle()?
            .downcast::<RawWindowHandle>()
            .ok()
            .context("native surface handle is not a RawWindowHandle")?;
        let RawWindowHandle::Wayland(handle) = *handle else {
            anyhow::bail!("native surface is not a Wayland surface");
        };
        self.surfaces.insert(tab, surface);
        Ok(WaylandObject(handle.surface.as_ptr() as usize))
    }

    pub fn set_active(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if let Some(previous) = self.active.filter(|previous| *previous != tab) {
            self.show(previous, false);
        }
        self.active = Some(tab);
        self.cursor = CursorStyle::Arrow;
        self.engine.send(Command::Activate(tab));
        self.show(tab, true);
        cx.notify();
    }

    /// Hides a closing tab's surface; [`Page::forget_tab`] frees it.
    pub fn remove_tab(&mut self, tab: TabId) {
        self.show(tab, false);
    }

    /// Frees a closed tab's surface once the engine no longer presents to it.
    pub fn forget_tab(&mut self, tab: TabId, window: &mut Window) {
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

    pub fn set_cursor(&mut self, tab: TabId, cursor: PageCursor, cx: &mut Context<Self>) {
        if self.active != Some(tab) {
            return;
        }
        self.cursor = match cursor {
            PageCursor::Default => CursorStyle::Arrow,
            PageCursor::Pointer => CursorStyle::PointingHand,
            PageCursor::Text => CursorStyle::IBeam,
        };
        cx.notify();
    }

    /// Shows or hides `tab`'s surface; a shown surface covers the page area.
    fn show(&self, tab: TabId, visible: bool) {
        let Some(surface) = self.surfaces.get(&tab) else {
            return;
        };
        let shown = surface.platform_surface().and_then(|platform| {
            if visible {
                platform.set_bounds(self.device_bounds)?;
            }
            platform.set_visible(visible)
        });
        if let Err(error) = shown {
            log::error!("tab {tab} surface: {error:#}");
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

    fn local(&self, position: Point<Pixels>) -> (f64, f64) {
        let p = position - self.origin;
        (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)))
    }

    /// Tells the engine the page area's size, and moves the active surface
    /// over it, when either changes.
    fn layout(&mut self, bounds: Bounds<Pixels>, scale: f32) {
        self.origin = bounds.origin;
        let size = (
            f32::from(bounds.size.width).round() as u32,
            f32::from(bounds.size.height).round() as u32,
            scale,
        );
        if self.sent_size != Some(size) {
            self.sent_size = Some(size);
            self.engine.send(Command::Resize {
                width: size.0,
                height: size.1,
                scale: f64::from(scale),
            });
        }
        let device_bounds = bounds.to_device_pixels(scale);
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
        if self.active != Some(tab) {
            return;
        }
        let hovered = !matches!(event, PlatformInput::MouseExited(_));
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
        match event {
            PlatformInput::MouseDown(event) => {
                self.focus.focus(window, cx);
                self.send_button(
                    true,
                    event.button,
                    event.position,
                    event.click_count,
                    &event.modifiers,
                );
            }
            PlatformInput::MouseUp(event) => {
                self.send_button(
                    false,
                    event.button,
                    event.position,
                    event.click_count,
                    &event.modifiers,
                );
            }
            PlatformInput::MouseMove(event) => {
                let (x, y) = self.local(event.position);
                self.send_input(PageInput::PointerMove {
                    x,
                    y,
                    modifiers: input::modifier_bits(&event.modifiers, event.pressed_button),
                });
            }
            PlatformInput::Scroll(event) => {
                let (x, y) = self.local(event.position);
                let (dx, dy, precise) = input::scroll_deltas(event.delta);
                self.send_input(PageInput::Scroll {
                    x,
                    y,
                    dx,
                    dy,
                    precise,
                    modifiers: input::modifier_bits(&event.modifiers, None),
                });
            }
            PlatformInput::MouseExited(_) => self.send_input(PageInput::PointerLeave),
            _ => {}
        }
    }

    fn send_button(
        &self,
        pressed: bool,
        button: MouseButton,
        position: Point<Pixels>,
        click_count: usize,
        modifiers: &Modifiers,
    ) {
        let (x, y) = self.local(position);
        self.send_input(PageInput::PointerButton {
            pressed,
            button: input::button_number(button),
            x,
            y,
            count: click_count as u32,
            modifiers: input::modifier_bits(modifiers, None),
        });
    }

    fn key(&mut self, keystroke: &Keystroke, pressed: bool) -> bool {
        let Some(keyval) = input::keyval(keystroke) else {
            return false;
        };
        self.send_input(PageInput::Key {
            pressed,
            keyval,
            keycode: 0,
            modifiers: input::modifier_bits(&keystroke.modifiers, None),
        });
        true
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity();
        div()
            .id("page")
            .size_full()
            .bg(gpui_kit::white())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                if page.key(&event.keystroke, true) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|page, event: &KeyUpEvent, _, cx| {
                if page.key(&event.keystroke, false) {
                    cx.stop_propagation();
                }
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
                            window.set_window_cursor_style(page.cursor);
                        }
                    },
                )
                .size_full(),
            )
    }
}
