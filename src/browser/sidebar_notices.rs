//! Sidebar notifications for completed tab operations and badge events.

use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Browser;
use super::style::scaled_px;
use crate::bookmarks::DeletedBookmarks;
use crate::engine::TabId;

const NOTICE_TIMEOUT: Duration = Duration::from_millis(5555);

#[derive(Default)]
pub(super) struct SidebarNotices {
    next_id: usize,
    items: Vec<Notice>,
    hovered: bool,
    timer_generation: usize,
}

struct Notice {
    id: usize,
    title: String,
    detail: String,
    action: NoticeAction,
}

enum NoticeAction {
    Restore(Vec<TabId>),
    RestoreBookmarks(DeletedBookmarks),
    Select(TabId),
}

impl Browser {
    pub(super) fn closed_notice_labels(
        &self,
        ids: impl Iterator<Item = TabId>,
    ) -> Vec<(TabId, String)> {
        if !self.prefs.borrow().bool("tabs.close_undo_notification") {
            return Vec::new();
        }
        ids.filter_map(|id| Some((id, self.tabs.get(&id)?.display_title().to_string())))
            .collect()
    }

    pub(super) fn show_close_notice(
        &mut self,
        labels: Vec<(TabId, String)>,
        cx: &mut Context<Self>,
    ) {
        let closed: Vec<_> = labels
            .into_iter()
            .filter(|(id, _)| !self.tabs.contains_key(id))
            .collect();
        if closed.len() < 2 {
            return;
        }
        let title = format!("{} tabs closed", closed.len());
        let details = closed
            .iter()
            .take(2)
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let ids = closed.into_iter().map(|(id, _)| id).collect();
        self.enqueue_sidebar_notice(title, details, NoticeAction::Restore(ids), cx);
    }

    pub(super) fn show_badge_notice(&mut self, tab: TabId, title: String, cx: &mut Context<Self>) {
        let existing = self
            .sidebar_notices
            .items
            .iter()
            .any(|notice| matches!(notice.action, NoticeAction::Select(id) if id == tab));
        if !existing {
            let detail = self.tabs[&tab].url.clone();
            self.enqueue_sidebar_notice(title, detail, NoticeAction::Select(tab), cx);
        }
    }

    pub(super) fn show_bookmark_undo(&mut self, deleted: DeletedBookmarks, cx: &mut Context<Self>) {
        let title = if deleted.len() == 1 {
            "1 bookmark deleted".into()
        } else {
            format!("{} bookmarks deleted", deleted.len())
        };
        self.enqueue_sidebar_notice(
            title,
            String::new(),
            NoticeAction::RestoreBookmarks(deleted),
            cx,
        );
    }

    fn enqueue_sidebar_notice(
        &mut self,
        title: String,
        detail: String,
        action: NoticeAction,
        cx: &mut Context<Self>,
    ) {
        let id = self.sidebar_notices.next_id;
        self.sidebar_notices.next_id += 1;
        self.sidebar_notices.items.push(Notice {
            id,
            title,
            detail,
            action,
        });
        if !self.sidebar_notices.hovered {
            self.schedule_sidebar_notice_expiry(id, cx);
        }
        cx.notify();
    }

    fn schedule_sidebar_notice_expiry(&self, id: usize, cx: &mut Context<Self>) {
        let generation = self.sidebar_notices.timer_generation;
        let timer = cx.background_executor().timer(NOTICE_TIMEOUT);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |browser, cx| {
                if browser.sidebar_notices.timer_generation == generation {
                    browser.dismiss_sidebar_notice(id, cx);
                }
            });
        })
        .detach();
    }

    fn set_sidebar_notices_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        let notices = &mut self.sidebar_notices;
        if notices.hovered == hovered {
            return;
        }
        notices.hovered = hovered;
        if hovered {
            notices.timer_generation = notices.timer_generation.wrapping_add(1);
            return;
        }
        for notice in &self.sidebar_notices.items {
            self.schedule_sidebar_notice_expiry(notice.id, cx);
        }
    }

    fn dismiss_sidebar_notice(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.take_sidebar_notice(id).is_some() {
            cx.notify();
        }
    }

    fn take_sidebar_notice(&mut self, id: usize) -> Option<Notice> {
        let items = &mut self.sidebar_notices.items;
        let index = items.iter().position(|notice| notice.id == id)?;
        let notice = items.remove(index);
        if items.is_empty() {
            self.sidebar_notices.hovered = false;
        }
        Some(notice)
    }

    fn run_sidebar_notice(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notice) = self.take_sidebar_notice(id) else {
            return;
        };
        match notice.action {
            NoticeAction::Restore(ids) => self.restore_closed_notice(&ids, window, cx),
            NoticeAction::RestoreBookmarks(deleted) => {
                if let Err(error) =
                    self.save_bookmark_change(|tree| tree.restore_deleted(&deleted), cx)
                {
                    self.show_bookmark_error(error, window, cx);
                }
            }
            NoticeAction::Select(tab) if self.tabs.contains_key(&tab) => {
                self.select_tab(tab, window, cx)
            }
            NoticeAction::Select(_) => (),
        }
        cx.notify();
    }

    pub(super) fn render_sidebar_notices(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let notices = &self.sidebar_notices.items;
        if notices.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .id("sidebar-notices")
                .on_hover(cx.listener(|browser, hovered: &bool, _, cx| {
                    browser.set_sidebar_notices_hover(*hovered, cx)
                }))
                .absolute()
                .bottom(scaled_px(6.))
                .left(scaled_px(5.))
                .right(scaled_px(5.))
                .gap(scaled_px(4.))
                .children(
                    notices
                        .iter()
                        .map(|notice| self.render_sidebar_notice(notice, cx)),
                ),
        )
    }

    fn render_sidebar_notice(&self, notice: &Notice, cx: &mut Context<Self>) -> AnyElement {
        let card = self.sidebar_notice_card(notice, cx);
        let Some(duration) = self.sidebar_appearance.animation else {
            return card.into_any_element();
        };
        card.with_animation(
            ("notice-in", notice.id),
            Animation::new(duration),
            |card, alpha| card.opacity(alpha),
        )
        .into_any_element()
    }

    fn sidebar_notice_card(&self, notice: &Notice, cx: &mut Context<Self>) -> Stateful<Div> {
        let appearance = &self.sidebar_appearance;
        let id = notice.id;
        v_flex()
            .id(("sidebar-notice", id))
            .occlude()
            .p(scaled_px(6.))
            .gap(scaled_px(3.))
            .rounded(scaled_px(appearance.radius))
            .border_1()
            .border_color(appearance.indent_line())
            .bg(appearance.toolbar_bg())
            .text_color(appearance.toolbar_fg())
            .shadow_md()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(notice.title.clone()),
            )
            .child(
                div()
                    .text_size(appearance.tab_font() * 0.84)
                    .truncate()
                    .child(notice.detail.clone()),
            )
            .child(self.render_notice_actions(notice, cx))
    }

    fn render_notice_actions(&self, notice: &Notice, cx: &mut Context<Self>) -> Div {
        let id = notice.id;
        let verb = match notice.action {
            NoticeAction::Restore(_) | NoticeAction::RestoreBookmarks(_) => Some("Undo"),
            NoticeAction::Select(tab) if tab != self.active && self.tabs.contains_key(&tab) => {
                Some("Switch to tab")
            }
            NoticeAction::Select(_) => None,
        };
        h_flex()
            .justify_end()
            .gap(scaled_px(6.))
            .child(
                self.notice_button("dismiss", "Dismiss").on_click(
                    cx.listener(move |this, _, _, cx| this.dismiss_sidebar_notice(id, cx)),
                ),
            )
            .when_some(verb, |row, verb| {
                row.child(self.notice_button("action", verb).on_click(
                    cx.listener(move |this, _, window, cx| this.run_sidebar_notice(id, window, cx)),
                ))
            })
    }

    fn notice_button(&self, id: &'static str, label: &'static str) -> Stateful<Div> {
        let hover = self.sidebar_appearance.hover_overlay();
        div()
            .id(id)
            .text_size(self.sidebar_appearance.tab_font() * 0.84)
            .px(scaled_px(4.))
            .py(scaled_px(3.))
            .rounded(scaled_px(3.))
            .hover(move |button| button.bg(hover))
            .child(label)
    }
}
