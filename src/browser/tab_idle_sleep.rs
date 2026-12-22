//! Schedule the next eligible background deadline without polling tab rows.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};

use super::{Browser, TabState, is_internal_url};
use crate::engine::TabId;

#[derive(Default)]
pub(super) struct IdleSleep {
    queue: IdleSleepQueue,
    timer: Option<(Instant, Task<()>)>,
}

#[derive(Default)]
struct IdleSleepQueue {
    timeout: Duration,
    // All candidates share the same timeout, so timestamp order is deadline order.
    candidates: BTreeSet<(Instant, TabId)>,
}

impl IdleSleepQueue {
    fn update(&mut self, id: TabId, since: Instant, eligible: bool) {
        if eligible {
            self.candidates.insert((since, id));
        } else {
            self.candidates.remove(&(since, id));
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        if self.timeout.is_zero() {
            return None;
        }
        let &(since, _) = self.candidates.first()?;
        Some(since + self.timeout)
    }

    fn take_due(&mut self, now: Instant) -> Vec<TabId> {
        let mut due = Vec::new();
        while self.next_deadline().is_some_and(|deadline| deadline <= now) {
            let (_, id) = self.candidates.pop_first().expect("deadline has a tab");
            due.push(id);
        }
        due
    }
}

impl TabState {
    fn can_auto_sleep(&self, active: bool, pinned: bool) -> bool {
        // A page load that never finishes (one stalled resource) must not keep a
        // background tab awake forever, so loading does not protect it.
        let in_use = active || pinned || self.playing || self.capturing;
        let document = !is_internal_url(&self.url);
        self.can_unload() && document && !in_use
    }
}

impl Browser {
    pub(super) fn refresh_idle_sleep_pref(&mut self, cx: &mut Context<Self>) {
        self.idle_sleep.queue.timeout = self.idle_sleep_timeout();
        self.schedule_idle_sleep(cx);
    }

    fn idle_sleep_timeout(&self) -> Duration {
        let minutes = self.prefs.borrow().int("tabs.auto_sleep_minutes") as u64;
        Duration::from_secs(minutes * 60)
    }

    pub(super) fn switch_idle_sleep_tabs(
        &mut self,
        previous: TabId,
        current: TabId,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        if previous == current {
            return;
        }
        self.forget_idle_sleep_tab(current);
        self.update_tab(previous, |tab| tab.background_since = Some(now));
        self.refresh_idle_sleep_tabs([previous], cx);
    }

    /// Gives a background tab a full interval again because browser-cli uses it.
    pub(super) fn restart_idle_sleep(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.suspend_idle_sleep_tab(id);
        self.update_tab(id, |tab| {
            if let Some(since) = tab.background_since.as_mut() {
                *since = Instant::now();
            }
        });
        self.refresh_idle_sleep_tabs([id], cx);
    }

    pub(super) fn forget_idle_sleep_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        let since = tab.background_since.take();
        self.remove_idle_sleep_candidate(id, since);
    }

    pub(super) fn suspend_idle_sleep_tab(&mut self, id: TabId) {
        let since = self.tabs.get(&id).and_then(|tab| tab.background_since);
        self.remove_idle_sleep_candidate(id, since);
    }

    pub(super) fn remove_idle_sleep_candidate(&mut self, id: TabId, since: Option<Instant>) {
        if let Some(since) = since {
            self.idle_sleep.queue.update(id, since, false);
        }
    }

    pub(super) fn refresh_idle_sleep_tabs(
        &mut self,
        ids: impl IntoIterator<Item = TabId>,
        cx: &mut Context<Self>,
    ) {
        for id in ids {
            let Some(since) = self.tabs.get(&id).and_then(|tab| tab.background_since) else {
                continue;
            };
            let eligible = self.can_auto_sleep(id);
            self.idle_sleep.queue.update(id, since, eligible);
        }
        self.schedule_idle_sleep(cx);
    }

    fn can_auto_sleep(&self, id: TabId) -> bool {
        self.tabs.get(&id).is_some_and(|tab| {
            tab.background_since.is_some()
                && tab.can_auto_sleep(self.active == id, self.tree.is_pinned(id))
        })
    }

    pub(super) fn schedule_idle_sleep(&mut self, cx: &mut Context<Self>) {
        let Some(deadline) = self.idle_sleep.queue.next_deadline() else {
            self.idle_sleep.timer = None;
            return;
        };
        // Leave the timer alone when other tabs change but the closest deadline does not.
        if self
            .idle_sleep
            .timer
            .as_ref()
            .is_some_and(|(armed, _)| *armed == deadline)
        {
            return;
        }
        let timer = cx
            .background_executor()
            .timer(deadline.saturating_duration_since(Instant::now()));
        let task = cx.spawn(async move |browser, cx| {
            timer.await;
            let _ = browser.update(cx, |this, cx| this.sleep_due_tabs(cx));
        });
        self.idle_sleep.timer = Some((deadline, task));
    }

    fn sleep_due_tabs(&mut self, cx: &mut Context<Self>) {
        self.idle_sleep.timer = None;
        self.idle_sleep.queue.timeout = self.idle_sleep_timeout();
        let due = self.idle_sleep.queue.take_due(Instant::now());
        let eligible: Vec<_> = due
            .into_iter()
            .filter(|&id| self.can_auto_sleep(id))
            .collect();
        if !eligible.is_empty() {
            self.request_idle_sleep(eligible, cx);
        }
        self.schedule_idle_sleep(cx);
    }

    fn request_idle_sleep(&mut self, eligible: Vec<TabId>, cx: &mut Context<Self>) {
        match self
            .engine
            .sleep_idle_tabs(self.window_controls.id, eligible)
        {
            Ok(slept) if !slept.is_empty() => {
                for id in slept {
                    self.mark_tab_unloaded(id);
                }
                cx.notify();
            }
            Ok(_) => {}
            Err(error) => self.report_window_error(anyhow::anyhow!("auto-sleep: {error}"), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::ViewLifecycle;
    use crate::prefs::{PrefValue, Prefs};

    #[test]
    fn timeout_is_editable_persisted_and_defaults_to_five_minutes() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let key = "tabs.auto_sleep_minutes";
        assert_eq!(prefs.int(key), 5);
        prefs.set(key, PrefValue::Int(0)).unwrap();
        assert_eq!(Prefs::load(&path).unwrap().int(key), 0);
        prefs.set(key, PrefValue::Int(12)).unwrap();
        assert_eq!(Prefs::load(&path).unwrap().int(key), 12);
    }

    #[test]
    fn sleep_deadline_is_inclusive_and_only_due_tabs_are_taken() {
        let start = Instant::now();
        let timeout = Duration::from_secs(60);
        let later = start + Duration::from_secs(15);
        let mut queue = IdleSleepQueue {
            timeout,
            ..IdleSleepQueue::default()
        };
        queue.update(41, later, true);
        queue.update(25, start, true);
        queue.update(29, start, true);
        assert_eq!(queue.next_deadline(), Some(start + timeout));
        assert!(queue.take_due(start + Duration::from_secs(59)).is_empty());
        assert_eq!(queue.take_due(start + timeout), [25, 29]);
        assert_eq!(queue.next_deadline(), Some(later + timeout));
        assert_eq!(queue.take_due(later + timeout), [41]);
        assert_eq!(queue.next_deadline(), None);
    }

    #[test]
    fn zero_stops_sleep_and_a_new_timeout_uses_the_existing_background_age() {
        let start = Instant::now();
        let checked = start + Duration::from_secs(90);
        let mut queue = IdleSleepQueue::default();
        queue.update(18, start, true);
        assert_eq!(queue.next_deadline(), None);
        assert!(queue.take_due(checked).is_empty());
        queue.timeout = Duration::from_secs(120);
        assert!(queue.take_due(checked).is_empty());
        queue.timeout = Duration::from_secs(60);
        assert_eq!(queue.take_due(checked), [18]);
    }

    #[test]
    fn reselection_restarts_the_interval_but_temporary_protection_does_not() {
        let start = Instant::now();
        let timeout = Duration::from_secs(60);
        let left_again = start + Duration::from_secs(30);
        let mut queue = IdleSleepQueue {
            timeout,
            ..IdleSleepQueue::default()
        };
        queue.update(80, start, true);
        queue.update(80, start, false);
        queue.update(80, left_again, true);
        assert!(queue.take_due(start + timeout).is_empty());
        queue.update(80, left_again, false);
        assert!(queue.take_due(left_again + timeout).is_empty());
        queue.update(80, left_again, true);
        assert_eq!(queue.take_due(left_again + timeout), [80]);
    }

    #[test]
    fn keep_loaded_removes_a_pending_deadline_and_clearing_it_restores_the_deadline() {
        let since = Instant::now();
        let timeout = Duration::from_secs(60);
        let mut queue = IdleSleepQueue {
            timeout,
            ..IdleSleepQueue::default()
        };
        let mut tab = TabState {
            url: "https://example.test/article".into(),
            ..TabState::default()
        };
        queue.update(41, since, tab.can_auto_sleep(false, false));
        assert_eq!(queue.next_deadline(), Some(since + timeout));
        tab.keep_loaded = true;
        queue.update(41, since, tab.can_auto_sleep(false, false));
        assert_eq!(queue.next_deadline(), None);
        assert!(queue.take_due(since + timeout).is_empty());
        tab.keep_loaded = false;
        queue.update(41, since, tab.can_auto_sleep(false, false));
        assert_eq!(queue.take_due(since + timeout), [41]);
    }

    #[test]
    fn protects_active_pinned_busy_native_and_unloaded_tabs_but_not_loading_or_idle_muted_tabs() {
        let mut tab = TabState {
            url: "https://example.test/article".into(),
            ..Default::default()
        };
        assert!(tab.can_auto_sleep(false, false));
        assert!(!tab.can_auto_sleep(true, false));
        assert!(!tab.can_auto_sleep(false, true));
        tab.loading = true;
        assert!(tab.can_auto_sleep(false, false));
        tab.loading = false;
        tab.playing = true;
        assert!(!tab.can_auto_sleep(false, false));
        tab.muted = true;
        assert!(!tab.can_auto_sleep(false, false));
        tab.playing = false;
        assert!(tab.can_auto_sleep(false, false));
        tab.capturing = true;
        assert!(!tab.can_auto_sleep(false, false));
        tab.capturing = false;
        tab.url = "about:config".into();
        assert!(!tab.can_auto_sleep(false, false));
        tab.url = "https://example.test/article".into();
        tab.view = ViewLifecycle::Unloaded;
        assert!(!tab.can_auto_sleep(false, false));
    }
}
