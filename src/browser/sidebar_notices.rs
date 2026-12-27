//! Sidebar notifications for completed tab operations and badge events.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::Browser;
use super::config_page::storage::clear_session_favicons;
use super::style::{self, scaled_px};
#[cfg(feature = "bookmarks")]
use crate::bookmarks::DeletedBookmarks;
use crate::browser::controls::sidebar_palette;
use crate::engine::{Command, TabId, downloads::Progress};
use crate::enpass::Attachment;

const NOTICE_TIMEOUT: Duration = Duration::from_millis(5555);
const INDETERMINATE_MARKER_WIDTH: f32 = 0.28;

#[derive(Default)]
pub(super) struct SidebarNotices {
    next_id: usize,
    items: Vec<Notice>,
    hovered: Option<usize>,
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
    #[cfg(feature = "bookmarks")]
    RestoreBookmarks(DeletedBookmarks),
    Select(TabId),
    CancelFaviconClear(Arc<AtomicBool>),
    StopReload,
    Download(u64, Progress),
    Failed,
}

impl NoticeAction {
    fn in_progress(&self) -> bool {
        matches!(
            self,
            Self::CancelFaviconClear(_) | Self::StopReload | Self::Download(_, Progress::Running)
        )
    }

    fn failed(&self) -> bool {
        matches!(self, Self::Download(_, Progress::Failed(_)) | Self::Failed)
    }

    /// A failure stays until the user dismisses it.
    fn expires(&self) -> bool {
        !self.in_progress() && !self.failed()
    }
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
        let Some((details, ids)) = close_notice_details(labels, |id| self.tabs.contains_key(&id))
        else {
            return;
        };
        let title = format!("{} tabs closed", ids.len());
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

    #[cfg(feature = "bookmarks")]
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

    pub(super) fn start_favicon_clear(&mut self, cx: &mut Context<Self>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let id = self.enqueue_sidebar_notice(
            "Clearing favicon caches".into(),
            "Local session and WebKit icons".into(),
            NoticeAction::CancelFaviconClear(cancel.clone()),
            cx,
        );
        let worker_cancel = cancel.clone();
        let task = cx
            .background_executor()
            .spawn(async move { clear_session_favicons(&worker_cancel) });
        cx.spawn(async move |browser, cx| {
            let result = task
                .await
                .map(|done| done && !cancel.load(Ordering::Relaxed));
            let _ = browser.update(cx, |browser, cx| {
                browser.finish_favicon_clear(id, result, cx)
            });
        })
        .detach();
    }

    fn finish_favicon_clear(
        &mut self,
        id: usize,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        if result == Ok(true) {
            self.engine.send(Command::ClearFavicons);
        }
        self.config_page
            .update(cx, |page, cx| page.favicon_clear_finished(result, cx));
        self.dismiss_sidebar_notice(id, cx);
    }

    pub(super) fn show_reload_progress(&mut self, detail: String, cx: &mut Context<Self>) -> usize {
        self.enqueue_sidebar_notice(
            "Reloading tabs".into(),
            detail,
            NoticeAction::StopReload,
            cx,
        )
    }

    pub(super) fn update_reload_progress(
        &mut self,
        id: usize,
        detail: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(notice) = self
            .sidebar_notices
            .items
            .iter_mut()
            .find(|notice| notice.id == id)
        {
            notice.detail = detail;
            cx.notify();
        }
    }

    pub(super) fn show_download_notice(
        &mut self,
        id: u64,
        name: String,
        progress: Progress,
        cx: &mut Context<Self>,
    ) {
        let (title, detail) = match progress {
            Progress::Running => ("Downloading", name),
            Progress::Finished => ("Download finished", name),
            Progress::Failed("network") => ("Download failed", format!("Network error: {name}")),
            Progress::Failed(reason) => ("Download failed", format!("{name}: {reason}")),
        };
        self.enqueue_sidebar_notice(
            title.into(),
            detail,
            NoticeAction::Download(id, progress),
            cx,
        );
    }

    pub(super) fn show_print_failure(&mut self, reason: String, cx: &mut Context<Self>) {
        self.enqueue_sidebar_notice("Printing failed".into(), reason, NoticeAction::Failed, cx);
    }

    pub(super) fn show_missing_passkey(
        &mut self,
        origin: &str,
        provider: Attachment,
        cx: &mut Context<Self>,
    ) {
        let detail = match provider {
            Attachment::Platform => format!("Enpass has no passkey for {origin}."),
            Attachment::CrossPlatform => {
                format!("This security key is not registered for {origin}.")
            }
        };
        self.enqueue_sidebar_notice("Passkey not found".into(), detail, NoticeAction::Failed, cx);
    }

    pub(super) fn replace_download_notice(
        &mut self,
        id: u64,
        name: String,
        progress: Progress,
        cx: &mut Context<Self>,
    ) {
        if let Some(running) = self.download_notice(id).map(|notice| notice.id) {
            self.dismiss_sidebar_notice(running, cx);
        }
        self.show_download_notice(id, name, progress, cx);
    }

    pub(super) fn rename_download_notice(&mut self, id: u64, name: String, cx: &mut Context<Self>) {
        if let Some(notice) = self.download_notice(id) {
            notice.detail = name;
            cx.notify();
        }
    }

    fn download_notice(&mut self, id: u64) -> Option<&mut Notice> {
        self.sidebar_notices.items.iter_mut().find(
            |notice| matches!(notice.action, NoticeAction::Download(download, _) if download == id),
        )
    }

    fn enqueue_sidebar_notice(
        &mut self,
        title: String,
        detail: String,
        action: NoticeAction,
        cx: &mut Context<Self>,
    ) -> usize {
        let id = self.sidebar_notices.next_id;
        let timed = action.expires();
        self.sidebar_notices.next_id += 1;
        self.sidebar_notices.items.push(Notice {
            id,
            title,
            detail,
            action,
        });
        if timed && self.sidebar_notices.hovered.is_none() {
            self.schedule_sidebar_notice_expiry(id, cx);
        }
        cx.notify();
        id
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

    fn set_sidebar_notice_hover(&mut self, id: usize, hovered: bool, cx: &mut Context<Self>) {
        let notices = &mut self.sidebar_notices;
        if hovered {
            notices.hovered = Some(id);
            notices.timer_generation = notices.timer_generation.wrapping_add(1);
            return;
        }
        if notices.hovered != Some(id) {
            return;
        }
        notices.hovered = None;
        for notice in self
            .sidebar_notices
            .items
            .iter()
            .filter(|notice| notice.action.expires())
        {
            self.schedule_sidebar_notice_expiry(notice.id, cx);
        }
    }

    pub(super) fn dismiss_sidebar_notice(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.take_sidebar_notice(id).is_some() {
            self.set_sidebar_notice_hover(id, false, cx);
            cx.notify();
        }
    }

    fn take_sidebar_notice(&mut self, id: usize) -> Option<Notice> {
        let items = &mut self.sidebar_notices.items;
        let index = items.iter().position(|notice| notice.id == id)?;
        Some(items.remove(index))
    }

    fn run_sidebar_notice(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notice) = self.take_sidebar_notice(id) else {
            return;
        };
        self.set_sidebar_notice_hover(id, false, cx);
        match notice.action {
            NoticeAction::Restore(ids) => self.restore_closed_notice(&ids, window, cx),
            #[cfg(feature = "bookmarks")]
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
            NoticeAction::CancelFaviconClear(cancel) => cancel.store(true, Ordering::Relaxed),
            NoticeAction::StopReload => self.stop_queued_reloads(),
            NoticeAction::Download(..) | NoticeAction::Failed => (),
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
                .absolute()
                .bottom(self.sidebar_footer_height() + scaled_px(6.))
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

    /// Download and failure notices above the page, for a window without its sidebar.
    pub(super) fn render_page_notices(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let cards = self
            .sidebar_notices
            .items
            .iter()
            .filter(|notice| {
                matches!(
                    notice.action,
                    NoticeAction::Download(..) | NoticeAction::Failed
                )
            })
            .map(|notice| self.render_sidebar_notice(notice, cx))
            .collect::<Vec<_>>();
        (!cards.is_empty()).then(|| v_flex().p(scaled_px(5.)).gap(scaled_px(4.)).children(cards))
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
        let failed = notice.action.failed();
        v_flex()
            .id(("sidebar-notice", id))
            .occlude()
            .on_hover(cx.listener(move |browser, hovered: &bool, _, cx| {
                browser.set_sidebar_notice_hover(id, *hovered, cx)
            }))
            .p(scaled_px(6.))
            .gap(scaled_px(3.))
            .rounded(scaled_px(appearance.radius))
            .plate(&sidebar_palette(appearance, appearance.toolbar_bg(), cx))
            .text_color(appearance.toolbar_fg())
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(notice.title.clone()),
            )
            .child(
                div()
                    .text_size(appearance.tab_font() * 0.84)
                    // The reason of a failure must stay readable.
                    .when(!failed, |detail| detail.truncate())
                    .child(notice.detail.clone()),
            )
            .when(notice.action.in_progress(), |card| {
                card.child(notice_progress_bar(appearance.accent_mark()))
            })
            .child(self.render_notice_actions(notice, cx))
    }

    fn render_notice_actions(&self, notice: &Notice, cx: &mut Context<Self>) -> Div {
        let id = notice.id;
        let verb = match notice.action {
            NoticeAction::Restore(_) => Some("Undo"),
            #[cfg(feature = "bookmarks")]
            NoticeAction::RestoreBookmarks(_) => Some("Undo"),
            NoticeAction::Select(tab) if tab != self.active && self.tabs.contains_key(&tab) => {
                Some("Switch to tab")
            }
            NoticeAction::Select(_) => None,
            NoticeAction::CancelFaviconClear(_) => Some("Cancel"),
            NoticeAction::StopReload => Some("Stop"),
            NoticeAction::Download(..) | NoticeAction::Failed => None,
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
            .role(Role::Button)
            .aria_label(label)
            .text_size(self.sidebar_appearance.tab_font() * 0.84)
            .px(scaled_px(4.))
            .py(scaled_px(3.))
            .rounded(scaled_px(3.))
            .hover(move |button| button.bg(hover))
            .child(label)
    }
}

fn close_notice_details(
    labels: Vec<(TabId, String)>,
    is_open: impl Fn(TabId) -> bool,
) -> Option<(String, Vec<TabId>)> {
    let mut closed = labels.into_iter().filter(|(id, _)| !is_open(*id));
    let (first_id, first) = closed.next()?;
    let (second_id, second) = closed.next()?;
    let details = format!("{first} · {second}");
    let ids = [first_id, second_id]
        .into_iter()
        .chain(closed.map(|(id, _)| id))
        .collect();
    Some((details, ids))
}

fn notice_progress_bar(accent: Rgba) -> Div {
    div()
        .h(scaled_px(4.))
        .flex()
        .justify_center()
        .bg(style::progress_track())
        .child(
            div()
                .h_full()
                .w(relative(INDETERMINATE_MARKER_WIDTH))
                .bg(accent),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{NoticeAction, Progress, close_notice_details};

    #[test]
    fn running_operation_notices_do_not_expire() {
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(NoticeAction::CancelFaviconClear(cancel).in_progress());
        assert!(NoticeAction::StopReload.in_progress());

        assert!(!NoticeAction::Restore(vec![8, 13]).in_progress());
        assert!(!NoticeAction::Select(21).in_progress());
    }

    #[test]
    fn only_a_finished_download_notice_expires() {
        for (progress, expires) in [
            (Progress::Running, false),
            (Progress::Finished, true),
            (Progress::Failed("network"), false),
        ] {
            assert_eq!(NoticeAction::Download(1, progress).expires(), expires);
        }
    }

    #[test]
    fn close_notice_uses_the_first_two_closed_titles_and_all_undo_ids() {
        let labels = [
            (1, "One"),
            (2, "Two"),
            (3, "Three"),
            (4, "Four"),
            (5, "Five"),
        ]
        .map(|(id, title)| (id, title.to_owned()));
        assert_eq!(
            close_notice_details(labels.to_vec(), |id| id == 1 || id == 3),
            Some(("Two · Four".into(), vec![2, 4, 5]))
        );
        assert!(close_notice_details(labels.to_vec(), |id| id != 2).is_none());
        assert!(close_notice_details(labels.to_vec(), |_| true).is_none());
    }
}
