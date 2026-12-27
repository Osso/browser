//! Context actions for the selected visits.

use crate::browser::style::scaled_px;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Metal as _, Palette};

use super::{Direction, HistoryPanel, HistoryPanelEvent, OpenMode, panel_icon, panel_row, style};
use crate::browser::style::icon;
use crate::history::Visit;

const MENU_WIDTH: f32 = 164.;
const BADGE_SIZE: f32 = 9.;
const COPY_BADGE: &[u8] = include_bytes!("../../../assets/icons/copy-badge.svg");

#[derive(Clone, Copy)]
pub(super) struct HistoryMenu {
    anchor: Point<Pixels>,
    selected: Option<usize>,
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    CopyUrls,
    CopyTitles,
    DeleteVisits,
    DeleteSites,
}

impl Action {
    fn icon(self) -> (&'static [u8], Option<&'static [u8]>) {
        match self {
            Self::Open => (include_bytes!("../../../assets/icons/reopen.svg"), None),
            Self::CopyUrls => (
                include_bytes!("../../../assets/icons/link.svg"),
                Some(COPY_BADGE),
            ),
            Self::CopyTitles => (
                include_bytes!("../../../assets/icons/title.svg"),
                Some(COPY_BADGE),
            ),
            Self::DeleteVisits => (icon::CLOCK, Some(icon::CLOSE)),
            Self::DeleteSites => (icon::WEB, Some(icon::CLOSE)),
        }
    }
}

const ITEMS: [(Action, &str); 5] = [
    (Action::Open, "Open"),
    (Action::CopyUrls, "Copy URLs"),
    (Action::CopyTitles, "Copy titles"),
    (Action::DeleteVisits, "Delete visits"),
    (Action::DeleteSites, "Delete sites"),
];

impl HistoryPanel {
    pub(super) fn show_menu(
        &mut self,
        visit: &Visit,
        anchor: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let id = visit.id;
        if !self.selection.contains(&id) {
            self.selection.clear();
            self.selection.insert(id);
        }
        self.menu = Some(HistoryMenu {
            anchor,
            selected: None,
        });
        cx.notify();
    }

    pub(in crate::browser) fn dismiss_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.menu.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    pub(in crate::browser) fn activate_focused_history_menu_item(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.menu else { return false };
        if let Some(index) = menu.selected {
            self.apply_menu_action(ITEMS[index].0, cx);
        }
        true
    }

    pub(in crate::browser) fn step_history_menu(
        &mut self,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.menu.as_mut() else {
            return false;
        };
        let next = match menu.selected {
            Some(index) => direction.adjacent(index, ITEMS.len(), true),
            None => direction.edge(ITEMS.len()),
        };
        menu.selected = next;
        cx.notify();
        true
    }

    pub(super) fn render_menu(
        &self,
        menu: HistoryMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let height = scaled_px(ITEMS.len() as f32 * style::TAB_HEIGHT + 2. * style::MARGIN);
        let left = menu
            .anchor
            .x
            .min(scaled_px(style::SIDEBAR_WIDTH - MENU_WIDTH));
        let bottom = (window.viewport_size().height - menu.anchor.y - height).max(px(0.));
        let show_icons = self.prefs.borrow().bool("menu.show_icons");
        v_flex()
            .id("history-context-menu")
            .absolute()
            .left(left)
            .bottom(bottom)
            .w(scaled_px(MENU_WIDTH))
            .p(scaled_px(style::MARGIN))
            .plate(&Palette::of(cx))
            .text_color(style::frame_fg())
            .rounded(scaled_px(style::RADIUS))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.dismiss_menu(cx);
            }))
            .children(ITEMS.into_iter().enumerate().map(|(index, item)| {
                menu_item(index, item, menu.selected == Some(index), show_icons, cx)
            }))
    }

    fn apply_menu_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let visits: Vec<_> = self.selected_visits().cloned().collect();
        self.clear_selection(cx);
        if visits.is_empty() {
            return;
        }
        if !matches!(action, Action::DeleteVisits | Action::DeleteSites) {
            cx.emit(HistoryPanelEvent::MenuAction);
        }
        match action {
            Action::Open => cx.emit(HistoryPanelEvent::Open {
                urls: vec![visits[0].url.clone()],
                mode: OpenMode::New {
                    activate: true,
                    after_active: false,
                },
            }),
            Action::CopyUrls => copy_lines(visits.into_iter().map(|visit| visit.url), cx),
            Action::CopyTitles => copy_lines(visits.into_iter().map(|visit| visit.title), cx),
            Action::DeleteVisits => self.delete_selection(&visits, cx),
            Action::DeleteSites => self.start_site_deletion(&visits, cx),
        }
    }

    pub(super) fn delete_selection(&mut self, visits: &[Visit], cx: &mut Context<Self>) {
        let result = self.history.borrow_mut().delete_visits(visits);
        self.finish_deletion(result, cx);
    }

    pub(super) fn finish_deletion(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.clear_error = result.err();
        if let Some(error) = &self.clear_error {
            log::error!("{error}");
        } else {
            cx.emit(HistoryPanelEvent::Changed);
        }
        self.refresh(cx);
    }
}

fn menu_item(
    index: usize,
    (action, label): (Action, &'static str),
    selected: bool,
    show_icons: bool,
    cx: &mut Context<HistoryPanel>,
) -> Stateful<Div> {
    panel_row(label, label)
        .role(Role::MenuItem)
        .when(selected, |row| row.bg(style::hover_overlay()))
        .children(show_icons.then(|| menu_icon(action)))
        .child(label)
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && let Some(menu) = &mut this.menu {
                menu.selected = Some(index);
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.apply_menu_action(action, cx)))
}

fn menu_icon(action: Action) -> Div {
    let (icon, badge) = action.icon();
    div()
        .relative()
        .size(scaled_px(style::FAVICON))
        .flex_none()
        .child(panel_icon(icon))
        .children(badge.map(|badge| {
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .bg(style::toolbar_bg())
                .child(panel_icon(badge).size(scaled_px(BADGE_SIZE)))
        }))
}

fn copy_lines(lines: impl Iterator<Item = String>, cx: &App) {
    let text = lines
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !text.is_empty() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}
