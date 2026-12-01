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
        self.tab_updates
            .pending
            .retain(|(update, _)| *update != kind);
        self.tab_updates.pending.push((kind, event));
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
        if self.tab_updates.pending.is_empty() {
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
