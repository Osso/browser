//! Delayed hover details and snapshots tied to the current tab hover.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{self, PREVIEW_EDGE as EDGE, scaled_px};
use super::{Browser, SidebarView, TabState};
use crate::engine::{Command, TabId};
use crate::prefs::Prefs;

const CAPTION_LINE: f32 = 19.;
const TOOLTIP_WIDTH: f32 = 280.;

#[derive(Default)]
pub(super) struct TabHover {
    next_request: u64,
    target: Option<HoverTarget>,
}

struct HoverTarget {
    id: TabId,
    request: u64,
    y: Pixels,
    display: Option<HoverDisplay>,
}

enum HoverDisplay {
    Tooltip,
    Preview(Option<Snapshot>),
}

struct Snapshot {
    image: Arc<Image>,
    aspect: f32,
}

impl Snapshot {
    fn decode((png, width, height): (Vec<u8>, u32, u32)) -> Self {
        Self {
            image: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
            aspect: height as f32 / width as f32,
        }
    }
}

impl TabHover {
    fn begin(&mut self, id: TabId, y: Pixels) -> u64 {
        self.next_request += 1;
        let request = self.next_request;
        self.target = Some(HoverTarget {
            id,
            request,
            y,
            display: None,
        });
        request
    }

    fn current(&mut self, id: TabId, request: u64) -> Option<&mut HoverTarget> {
        self.target
            .as_mut()
            .filter(|target| target.id == id && target.request == request)
    }
}

impl Browser {
    pub(super) fn register_tab_hover(
        &self,
        row: Stateful<Div>,
        id: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row.on_hover(cx.listener(move |this, entered: &bool, window, cx| {
            if *entered {
                this.schedule_tab_hover(id, window, cx);
            } else {
                this.leave_tab_hover(id, cx);
            }
        }))
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            this.move_tab_hover(id, event.position.y, cx);
        }))
    }

    pub(super) fn clear_tab_hover(&mut self) {
        self.tab_hover.target = None;
    }

    fn leave_tab_hover(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self
            .tab_hover
            .target
            .as_ref()
            .is_some_and(|target| target.id == id)
        {
            self.clear_tab_hover();
            cx.notify();
        }
    }

    fn schedule_tab_hover(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if cx.has_active_drag() {
            return;
        }
        let request = self.tab_hover.begin(id, window.mouse_position().y);
        let delay = hover_delay(&self.prefs.borrow());
        let timer = cx.background_executor().timer(delay);
        cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |browser, _, cx| {
                browser.reveal_tab_hover(id, request, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn move_tab_hover(&mut self, id: TabId, y: Pixels, cx: &mut Context<Self>) {
        let Some(target) = self
            .tab_hover
            .target
            .as_mut()
            .filter(|target| target.id == id)
        else {
            return;
        };
        let prefs = self.prefs.borrow();
        if prefs.bool("tabs.preview") && prefs.bool("tabs.preview_follow_mouse") && target.y != y {
            target.y = y;
            if target.display.is_some() {
                cx.notify();
            }
        }
    }

    fn reveal_tab_hover(&mut self, id: TabId, request: u64, cx: &mut Context<Self>) {
        let Some(target) = self.tab_hover.current(id, request) else {
            return;
        };
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        let prefs = self.prefs.borrow();
        if !prefs.bool("tabs.preview") {
            target.display = Some(HoverDisplay::Tooltip);
        } else if super::is_internal_url(&tab.url)
            || tab.url.is_empty()
            || tab.view == super::ViewLifecycle::Unloaded
        {
            target.display = Some(HoverDisplay::Preview(None));
        } else {
            self.engine.send(Command::TabSnapshot {
                tab: id,
                request,
                crop: crop_percentage(&prefs),
            });
            return;
        }
        cx.notify();
    }

    pub(super) fn receive_tab_snapshot(
        &mut self,
        id: TabId,
        request: u64,
        pixels: Option<(Vec<u8>, u32, u32)>,
    ) {
        if let Some(target) = self.tab_hover.current(id, request) {
            target.display = Some(HoverDisplay::Preview(pixels.map(Snapshot::decode)));
        }
    }

    pub(super) fn render_tab_hover(&self, window: &Window) -> Option<impl IntoElement> {
        let (target, tab) = self.visible_hover()?;
        let prefs = self.prefs.borrow();
        let settings = PopupSettings::read(&prefs, window.viewport_size());
        let display = target.display.as_ref()?;
        let (position, width, card) = match display {
            HoverDisplay::Tooltip => self.tooltip_card(tab, target.y, &prefs, settings.viewport),
            HoverDisplay::Preview(snapshot) if settings.fits => {
                let panel = settings.geometry(target.y, snapshot.as_ref());
                let card =
                    self.popup_preview(tab, snapshot.as_ref(), &settings, panel.image_height);
                (panel.origin, settings.width, card)
            }
            HoverDisplay::Preview(_) if settings.popup_without_fallback(&prefs) => {
                self.tooltip_card(tab, target.y, &prefs, settings.viewport)
            }
            HoverDisplay::Preview(_) => return None,
        };
        Some(deferred(
            div()
                .absolute()
                .left(position.x)
                .top(position.y)
                .w(width)
                .child(card),
        ))
    }

    fn visible_hover(&self) -> Option<(&HoverTarget, &TabState)> {
        let target = self.tab_hover.target.as_ref()?;
        let tabs_visible =
            self.sidebar_view == SidebarView::Tabs && !self.sidebar_is_previewing_or_filtering();
        let menu_open = self.hidden_panels_open || self.tab_menu.is_some();
        if !tabs_visible || menu_open || !self.selection.is_empty() {
            return None;
        }
        Some((target, self.tabs.get(&target.id)?))
    }

    pub(super) fn inline_hover_id(&self, viewport: Size<Pixels>) -> Option<TabId> {
        let (target, _) = self.visible_hover()?;
        let (prefs, display) = (self.prefs.borrow(), target.display.as_ref()?);
        let is_inline = prefs.str("tabs.preview_mode") == "i";
        let use_fallback = prefs.str("tabs.preview_popup_fallback") == "i";
        let popup_fits = PopupSettings::read(&prefs, viewport).fits;
        let shows_inline = is_inline || (use_fallback && !popup_fits);
        (shows_inline && matches!(display, HoverDisplay::Preview(Some(_)))).then_some(target.id)
    }

    fn inline_preview(&self, id: TabId) -> Option<(&Snapshot, Pixels)> {
        let (target, _) = self.visible_hover().filter(|(target, _)| target.id == id)?;
        let HoverDisplay::Preview(Some(snapshot)) = target.display.as_ref()? else {
            return None;
        };
        let configured = self.prefs.borrow().int("tabs.preview_inline_height");
        let height = if configured > 0 {
            scaled_px(configured as f32)
        } else {
            scaled_px(style::SIDEBAR_WIDTH * snapshot.aspect)
        };
        Some((snapshot, height))
    }

    pub(super) fn inline_hover_height(&self, id: TabId) -> Option<Pixels> {
        self.inline_preview(id).map(|(_, height)| height)
    }

    pub(super) fn render_inline_hover(&self, id: TabId) -> Option<impl IntoElement> {
        let (snapshot, height) = self.inline_preview(id)?;
        Some(
            div()
                .flex_none()
                .overflow_hidden()
                .rounded(scaled_px(self.sidebar_appearance.radius))
                .child(
                    img(snapshot.image.clone())
                        .w_full()
                        .h(height)
                        .object_fit(ObjectFit::Cover),
                ),
        )
    }

    fn popup_preview(
        &self,
        tab: &TabState,
        snapshot: Option<&Snapshot>,
        settings: &PopupSettings,
        height: Pixels,
    ) -> AnyElement {
        let card = self
            .hover_card()
            .when_some(snapshot, |card, snapshot| {
                card.child(
                    img(snapshot.image.clone())
                        .w_full()
                        .h(height)
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(settings.title > 0, |card| {
                card.child(caption(&tab.title, settings.title))
            })
            .when(settings.url > 0, |card| {
                card.child(caption(&tab.url, settings.url))
            });
        let Some(duration) = self.sidebar_appearance.animation else {
            return card.into_any_element();
        };
        card.with_animation(
            "hover-preview",
            Animation::new(duration),
            |card, progress| card.opacity(progress),
        )
        .into_any_element()
    }

    fn hover_card(&self) -> Div {
        let appearance = &self.sidebar_appearance;
        v_flex()
            .w_full()
            .overflow_hidden()
            .rounded(scaled_px(appearance.radius))
            .border_1()
            .border_color(appearance.indent_line())
            .bg(appearance.frame_bg())
            .text_color(appearance.frame_fg())
            .text_size(style::tab_font())
            .shadow_lg()
            .when_some(appearance.font.clone(), |card, font| card.font_family(font))
    }

    fn tooltip_card(
        &self,
        tab: &TabState,
        y: Pixels,
        prefs: &Prefs,
        viewport: Size<Pixels>,
    ) -> (Point<Pixels>, Pixels, AnyElement) {
        let url = tooltip_url(&tab.url, prefs.str("tabs.url_in_tooltip"));
        let container = tab
            .container
            .as_deref()
            .and_then(|id| self.containers.find(id));
        let show_container = prefs.bool("tabs.container_in_tooltip");
        let card = self
            .hover_card()
            .child(caption(&tab.title, 1))
            .when(!url.is_empty(), |card| card.child(caption(&url, 1)))
            .when_some(container.filter(|_| show_container), |card, container| {
                card.child(caption(&container.name, 1))
            });
        let edge = scaled_px(EDGE);
        let width = scaled_px(TOOLTIP_WIDTH).min(viewport.width);
        let x = (scaled_px(style::SIDEBAR_WIDTH) + edge).min(viewport.width - width);
        let top = y.min((viewport.height - scaled_px(3. * CAPTION_LINE + EDGE)).max(px(0.)));
        (point(x, top), width, card.into_any_element())
    }
}

fn caption(text: &str, lines: usize) -> Div {
    div()
        .px(scaled_px(EDGE))
        .line_height(scaled_px(CAPTION_LINE))
        .line_clamp(lines)
        .child(text.to_owned())
}

fn hover_delay(prefs: &Prefs) -> Duration {
    let millis = if prefs.bool("tabs.preview") {
        prefs.int("tabs.preview_delay")
    } else if prefs.bool("tabs.force_update_tooltip") {
        0
    } else {
        prefs.int("sidebar.tooltip_delay")
    };
    Duration::from_millis(millis as u64)
}

fn tooltip_url(url: &str, mode: &str) -> String {
    match mode {
        "none" => String::new(),
        "stripped" => url.split('?').next().unwrap_or_default().to_owned(),
        _ => url.to_owned(),
    }
}

fn crop_percentage(prefs: &Prefs) -> u8 {
    if prefs.str("tabs.preview_mode") == "i" {
        return 0;
    }
    let crop = prefs.int("tabs.preview_crop_right");
    let width = prefs.int("tabs.preview_popup_width");
    (crop * 100 / (width + crop)) as u8
}

struct PopupSettings {
    viewport: Size<Pixels>,
    width: Pixels,
    page_left: Pixels,
    right: bool,
    x: Pixels,
    y: Pixels,
    fits: bool,
    title: usize,
    url: usize,
}

struct PopupGeometry {
    origin: Point<Pixels>,
    image_height: Pixels,
}

impl PopupSettings {
    fn read(prefs: &Prefs, viewport: Size<Pixels>) -> Self {
        let width = scaled_px(prefs.int("tabs.preview_popup_width") as f32);
        let page_left = scaled_px(style::SIDEBAR_WIDTH + EDGE);
        let fits = prefs.str("tabs.preview_mode") == "p" && viewport.width - page_left >= width;
        Self {
            viewport,
            width,
            page_left,
            fits,
            right: prefs.str("tabs.preview_side") == "left",
            x: scaled_px(prefs.int("tabs.preview_offset_x") as f32),
            y: scaled_px(prefs.int("tabs.preview_offset_y") as f32),
            title: prefs.int("tabs.preview_title") as usize,
            url: prefs.int("tabs.preview_url") as usize,
        }
    }

    fn popup_without_fallback(&self, prefs: &Prefs) -> bool {
        prefs.str("tabs.preview_mode") == "p" && prefs.str("tabs.preview_popup_fallback") == "n"
    }

    fn geometry(&self, y: Pixels, snapshot: Option<&Snapshot>) -> PopupGeometry {
        let right = self.viewport.width - self.width;
        let x = if self.right {
            right - scaled_px(EDGE)
        } else {
            self.page_left
        };
        let captions = scaled_px((self.title + self.url) as f32 * CAPTION_LINE + 2.);
        let max_image = (self.viewport.height - captions).max(px(0.));
        let image_height = snapshot.map_or(px(0.), |snapshot| {
            (self.width * snapshot.aspect).min(max_image)
        });
        let bottom = (self.viewport.height - image_height - captions).max(px(0.));
        PopupGeometry {
            origin: point(
                (x + self.x).clamp(self.page_left, right),
                (y + self.y).clamp(px(0.), bottom),
            ),
            image_height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TabHover, px, tooltip_url};

    #[test]
    fn an_old_snapshot_cannot_replace_the_current_hover_even_for_the_same_tab() {
        let mut hover = TabHover::default();
        let first = hover.begin(41, px(50.));
        let second = hover.begin(41, px(82.));
        assert!(hover.current(41, first).is_none());
        assert!(hover.current(42, second).is_none());
        assert_eq!(hover.current(41, second).unwrap().y, px(82.));
    }

    #[test]
    fn stripped_tooltip_urls_omit_queries() {
        let url = "https://example.com/private?token=456";
        assert_eq!(tooltip_url(url, "full"), url);
        assert_eq!(tooltip_url(url, "stripped"), "https://example.com/private");
        assert!(tooltip_url(url, "none").is_empty());
    }
}
