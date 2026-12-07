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
        let pending = std::mem::take(&mut self.tab_updates.pending);
        let (apply, keep): (Vec<_>, Vec<_>) = pending
            .into_iter()
            .partition(|(kind, _)| tab.is_none_or(|tab| kind.tab() == tab));
        self.tab_updates.pending = keep;
        if tab.is_none() {
            self.tab_updates.timer = None;
        }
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
        for event in [title(1, "Old"), audio, title(2, "Other"), title(1, "New")] {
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
                _ => "mismatch".into(),
            })
            .collect();
        assert_eq!(pending, ["audio 1", "title 2 Other", "title 1 New"]);
        assert!(
            RowUpdate::from_event(&Event::Uri {
                tab: 1,
                uri: String::new()
            })
            .is_none()
        );
    }
}
