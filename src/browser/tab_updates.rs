use std::time::Duration;

use gpui_kit::{Context, Task, Window};

use super::Browser;
use crate::engine::{Event, TabId};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowUpdate {
    Title(TabId),
    Favicon(TabId),
    Audio(TabId),
}

impl RowUpdate {
    pub(super) fn from_event(event: &Event) -> Option<Self> {
        match *event {
            Event::Title { tab, .. } => Some(Self::Title(tab)),
            Event::Favicon { tab, .. } => Some(Self::Favicon(tab)),
            Event::Audio { tab, .. } => Some(Self::Audio(tab)),
            _ => None,
        }
    }

    fn tab(self) -> TabId {
        match self {
            Self::Title(tab) | Self::Favicon(tab) | Self::Audio(tab) => tab,
        }
    }
}

#[derive(Default)]
pub(super) struct TabUpdates {
    pending: Vec<(RowUpdate, Event)>,
    timer: Option<Task<()>>,
}

impl TabUpdates {
    fn buffer(&mut self, kind: RowUpdate, event: Event) {
        self.pending.retain(|(update, _)| *update != kind);
        self.pending.push((kind, event));
    }

    /// Removes the updates for `tab`, or every update and the flush timer.
    fn take(&mut self, tab: Option<TabId>) -> Vec<(RowUpdate, Event)> {
        let (apply, keep) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|(kind, _)| tab.is_none_or(|tab| kind.tab() == tab));
        self.pending = keep;
        if tab.is_none() {
            self.timer = None;
        }
        apply
    }
}

impl Browser {
    pub(super) fn queue_tab_metadata(
        &mut self,
        kind: RowUpdate,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let millis = self.prefs.borrow().int("tabs.update_delay") as u64;
        if millis == 0 {
            self.flush_tab_metadata(None, window, cx);
            self.dispatch_engine_event(event, window, cx);
            cx.notify();
            return;
        }
        if self.tab_updates.timer.is_some() {
            self.tab_updates.buffer(kind, event);
            return;
        }
        self.dispatch_engine_event(event, window, cx);
        cx.notify();
        self.tab_updates.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(millis))
                .await;
            let _ = this.update_in(cx, |browser, window, cx| {
                browser.flush_tab_metadata(None, window, cx)
            });
        }));
    }

    pub(super) fn flush_tab_metadata(
        &mut self,
        tab: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let apply = self.tab_updates.take(tab);
        if !apply.is_empty() {
            cx.notify();
        }
        for (_, update) in apply {
            self.dispatch_engine_event(update, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RowUpdate, TabUpdates};
    use crate::engine::Event;

    fn title(tab: u64, title: &str) -> Event {
        Event::Title {
            tab,
            title: title.into(),
        }
    }

    #[test]
    fn buffering_keeps_only_the_latest_update_of_each_kind_per_tab() {
        let audio = Event::Audio {
            tab: 1,
            playing: true,
            muted: false,
        };
        let mut updates = TabUpdates::default();
        let favicon = |uri: &str| Event::Favicon {
            tab: 1,
            uri: Some(uri.into()),
            png: None,
        };
        for event in [
            title(1, "Old"),
            audio,
            favicon("old.ico"),
            title(2, "Other"),
            favicon("new.ico"),
            title(1, "New"),
        ] {
            let kind = RowUpdate::from_event(&event).unwrap();
            updates.buffer(kind, event);
        }
        let pending: Vec<_> = updates
            .pending
            .iter()
            .map(|(kind, event)| match (kind, event) {
                (RowUpdate::Title(tab), Event::Title { title, .. }) => {
                    format!("title {tab} {title}")
                }
                (RowUpdate::Audio(tab), Event::Audio { .. }) => format!("audio {tab}"),
                (RowUpdate::Favicon(tab), Event::Favicon { uri, .. }) => {
                    format!("favicon {tab} {}", uri.as_deref().unwrap_or_default())
                }
                _ => "mismatch".into(),
            })
            .collect();
        assert_eq!(
            pending,
            [
                "audio 1",
                "title 2 Other",
                "favicon 1 new.ico",
                "title 1 New"
            ]
        );
        assert!(
            RowUpdate::from_event(&Event::Uri {
                tab: 1,
                uri: String::new()
            })
            .is_none()
        );
    }

    #[test]
    fn flushing_one_tab_keeps_the_other_tabs_pending_updates() {
        let mut updates = TabUpdates::default();
        for event in [title(1, "One"), title(2, "Two"), title(1, "Uno")] {
            updates.buffer(RowUpdate::from_event(&event).unwrap(), event);
        }
        let tabs = |pending: &[(RowUpdate, Event)]| {
            pending
                .iter()
                .map(|(kind, _)| kind.tab())
                .collect::<Vec<_>>()
        };
        assert_eq!(tabs(&updates.take(Some(1))), [1]);
        assert_eq!(tabs(&updates.pending), [2]);
        assert_eq!(tabs(&updates.take(None)), [2]);
        assert!(updates.pending.is_empty());
    }
}
