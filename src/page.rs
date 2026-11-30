//! The page area: paints the active tab's latest WebKit frame and forwards
//! pointer, scroll, key and focus input to the engine.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use smallvec::smallvec;

use crate::engine::{Command, Engine, Frame, PageCursor, TabId};
use crate::input::{self, PageInput};

pub struct Page {
    engine: Rc<Engine>,
    focus: FocusHandle,
    active: Option<TabId>,
    images: HashMap<TabId, Arc<RenderImage>>,
    /// Images replaced since the last paint; their atlas tiles are freed on
    /// the next paint, once no presented frame uses them.
    retired: Vec<Arc<RenderImage>>,
    cursor: CursorStyle,
    origin: Point<Pixels>,
    sent_size: Option<(u32, u32, f32)>,
    dragging: bool,
    stats: FrameStats,
    _focus_subscriptions: [Subscription; 2],
}

impl Page {
    pub fn new(engine: Rc<Engine>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let focus_in = cx.on_focus(&focus, window, |page, _, _| page.send_focus(true));
        let focus_out = cx.on_blur(&focus, window, |page, _, _| page.send_focus(false));
        Self {
            engine,
            focus,
            active: None,
            images: HashMap::new(),
            retired: Vec::new(),
            cursor: CursorStyle::Arrow,
            origin: Point::default(),
            sent_size: None,
            dragging: false,
            stats: FrameStats::default(),
            _focus_subscriptions: [focus_in, focus_out],
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn set_active(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if let Some(previous) = self.active.and_then(|id| self.images.get(&id)) {
            // Keep the pixels for switching back, free the atlas tile.
            self.retired.push(previous.clone());
        }
        self.active = Some(tab);
        self.cursor = CursorStyle::Arrow;
        self.engine.send(Command::Activate(tab));
        cx.notify();
    }

    pub fn remove_tab(&mut self, tab: TabId) {
        if let Some(image) = self.images.remove(&tab) {
            self.retired.push(image);
        }
    }

    pub fn show_frame(&mut self, tab: TabId, frame: Frame, cx: &mut Context<Self>) {
        let started = Instant::now();
        let Some(buffer) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else {
            log::error!("frame {}x{} has the wrong size", frame.width, frame.height);
            return;
        };
        let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]));
        if let Some(old) = self.images.insert(tab, image) {
            self.retired.push(old);
        }
        self.stats.record(started.elapsed());
        if self.active == Some(tab) {
            cx.notify();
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

    /// Tells the engine the page area's size when it changes.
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
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.dragging = true;
        let (x, y) = self.local(event.position);
        self.send_input(PageInput::PointerButton {
            pressed: true,
            button: input::button_number(event.button),
            x,
            y,
            count: event.click_count as u32,
            modifiers: input::modifier_bits(&event.modifiers, None),
        });
    }

    fn mouse_up(&mut self, event: &MouseUpEvent) {
        self.dragging = false;
        let (x, y) = self.local(event.position);
        self.send_input(PageInput::PointerButton {
            pressed: false,
            button: input::button_number(event.button),
            x,
            y,
            count: event.click_count as u32,
            modifiers: input::modifier_bits(&event.modifiers, None),
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent) {
        let (x, y) = self.local(event.position);
        self.send_input(PageInput::PointerMove {
            x,
            y,
            modifiers: input::modifier_bits(&event.modifiers, event.pressed_button),
        });
    }

    fn scroll(&mut self, event: &ScrollEvent) {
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

    fn key(&mut self, keystroke: &Keystroke, pressed: bool) -> bool {
        let Some(keyval) = input::keyval(keystroke) else {
            return false;
        };
        self.send_input(PageInput::Key {
            pressed,
            keyval,
            modifiers: input::modifier_bits(&keystroke.modifiers, None),
        });
        true
    }

    fn take_paint_state(&mut self) -> (Option<Arc<RenderImage>>, Vec<Arc<RenderImage>>) {
        let image = self.active.and_then(|tab| self.images.get(&tab).cloned());
        (image, std::mem::take(&mut self.retired))
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity();
        let prepaint_page = page.clone();
        div()
            .id("page")
            .size_full()
            .bg(gpui_kit::white())
            .track_focus(&self.focus)
            .cursor(self.cursor)
            .on_any_mouse_down(cx.listener(|page, event, window, cx| {
                page.mouse_down(event, window, cx);
                cx.stop_propagation();
            }))
            .on_scroll(cx.listener(|page, event, _, cx| {
                page.scroll(event);
                cx.stop_propagation();
            }))
            .on_hover(cx.listener(|page, hovered: &bool, _, _| {
                if !*hovered && !page.dragging {
                    page.send_input(PageInput::PointerLeave);
                }
            }))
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
                        prepaint_page.update(cx, |page, _| page.layout(bounds, scale));
                        window.insert_hitbox(bounds, HitboxBehavior::Normal)
                    },
                    move |bounds, hitbox, window, cx| {
                        let (image, retired) = page.update(cx, |page, _| page.take_paint_state());
                        for old in retired {
                            if let Err(error) = window.drop_image(old) {
                                log::error!("free frame: {error}");
                            }
                        }
                        if let Some(image) = image
                            && let Err(error) = window.paint_image(
                                bounds,
                                bounds,
                                Corners::default(),
                                image,
                                0,
                                false,
                            )
                        {
                            log::error!("paint frame: {error}");
                        }
                        register_pointer_listeners(&page, hitbox, window);
                    },
                )
                .size_full(),
            )
    }
}

/// Moves and releases go to the page while hovered, and anywhere during a
/// drag that started on it.
fn register_pointer_listeners(page: &Entity<Page>, hitbox: Hitbox, window: &mut Window) {
    let move_page = page.clone();
    let move_hitbox = hitbox.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        move_page.update(cx, |page, _| {
            if page.dragging || move_hitbox.is_hovered(window) {
                page.mouse_move(event);
            }
        });
    });
    let up_page = page.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        up_page.update(cx, |page, _| {
            if page.dragging || hitbox.is_hovered(window) {
                page.mouse_up(event);
            }
        });
    });
}

/// Logs frame rate and GPUI-side conversion cost every five seconds.
#[derive(Default)]
struct FrameStats {
    since: Option<Instant>,
    frames: u32,
    convert: Duration,
}

impl FrameStats {
    fn record(&mut self, convert: Duration) {
        let since = *self.since.get_or_insert_with(Instant::now);
        self.frames += 1;
        self.convert += convert;
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(5) {
            log::info!(
                "frames: {:.1}/s, gpui convert {:.2} ms/frame",
                f64::from(self.frames) / elapsed.as_secs_f64(),
                self.convert.as_secs_f64() * 1000.0 / f64::from(self.frames),
            );
            *self = Self::default();
        }
    }
}
