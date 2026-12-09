use std::collections::{HashMap, VecDeque};

use gpui_kit::{Context, Window};

use super::{Browser, is_internal_url};
use crate::engine::{Command, TabId};
use crate::tabs::TabTree;

#[derive(Default)]
pub(super) struct ReloadQueue {
    waiting: VecDeque<TabId>,
    running: HashMap<TabId, bool>,
    total: usize,
    notice: Option<usize>,
}

impl ReloadQueue {
    pub(super) fn is_pending(&self, tab: TabId) -> bool {
        self.waiting.contains(&tab)
    }

    fn enqueue(&mut self, ids: impl IntoIterator<Item = TabId>) {
        if self.is_idle() {
            self.total = 0;
        }
        for id in ids {
            if !self.running.contains_key(&id) && !self.waiting.contains(&id) {
                self.waiting.push_back(id);
                self.total += 1;
            }
        }
    }

    fn fill_slots(&mut self, limit: usize) -> Vec<TabId> {
        let slots = limit
            .saturating_sub(self.running.len())
            .min(self.waiting.len());
        let ready: Vec<_> = self.waiting.drain(..slots).collect();
        self.running.extend(ready.iter().map(|&id| (id, false)));
        ready
    }

    fn observe_loading(&mut self, id: TabId, loading: bool) -> bool {
        if loading {
            if let Some(observed_start) = self.running.get_mut(&id) {
                *observed_start = true;
            }
            return false;
        }
        let started = self.running.get(&id) == Some(&true);
        started && self.running.remove(&id).is_some()
    }

    fn forget(&mut self, id: TabId) -> bool {
        self.waiting.retain(|&queued| queued != id);
        self.running.remove(&id).is_some()
    }

    fn is_idle(&self) -> bool {
        self.running.is_empty() && self.waiting.is_empty()
    }

    fn progress(&self) -> String {
        let completed = self.total - self.running.len() - self.waiting.len();
        format!("{completed} of {} complete", self.total)
    }
}

impl Browser {
    pub(super) fn reload_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = reload_targets(&self.tree, ids, |id| self.has_reloadable_url(id));
        self.tab_reload.enqueue(targets);
        self.start_queued_reloads(window, cx);
    }

    fn has_reloadable_url(&self, id: TabId) -> bool {
        self.tabs
            .get(&id)
            .is_some_and(|tab| !tab.url.is_empty() && !is_internal_url(&tab.url))
    }

    fn start_queued_reloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let limit = self.prefs.borrow().int("tabs.reload_limit") as usize;
        loop {
            let ready = self.tab_reload.fill_slots(limit);
            if ready.is_empty() {
                break;
            }
            for id in ready {
                self.start_one_reload(id, window, cx);
            }
        }
        self.update_reload_notice(cx);
    }

    fn start_one_reload(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_reloadable_url(id) {
            self.tab_reload.forget(id);
            return;
        }
        if !self.wake_tab(id, window, cx) {
            self.engine.send(Command::Reload(id));
            return;
        }
        if self.is_unloaded(id) {
            self.tab_reload.forget(id);
        }
    }

    pub(super) fn observe_reload_loading(
        &mut self,
        id: TabId,
        loading: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_reload.observe_loading(id, loading) {
            self.start_queued_reloads(window, cx);
        }
    }

    pub(super) fn skip_retired_reload(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_reload.forget(id) {
            self.start_queued_reloads(window, cx);
        }
    }

    fn update_reload_notice(&mut self, cx: &mut Context<Self>) {
        if self.tab_reload.is_idle() {
            if let Some(id) = self.tab_reload.notice.take() {
                self.dismiss_sidebar_notice(id, cx);
            }
            return;
        }
        let progress = self.tab_reload.progress();
        if let Some(id) = self.tab_reload.notice {
            self.update_reload_progress(id, progress, cx);
        } else if !self.tab_reload.waiting.is_empty()
            && self.prefs.borrow().bool("tabs.reload_limit_notice")
        {
            self.tab_reload.notice = Some(self.show_reload_progress(progress, cx));
        }
    }

    pub(super) fn stop_queued_reloads(&mut self) {
        self.tab_reload.total -= self.tab_reload.waiting.len();
        self.tab_reload.waiting.clear();
        self.tab_reload.notice = None;
    }
}

/// A folded target reloads its whole hidden branch; an expanded one reloads only itself.
fn reload_targets(tree: &TabTree, ids: &[TabId], reloadable: impl Fn(TabId) -> bool) -> Vec<TabId> {
    ids.iter()
        .flat_map(|&id| {
            if tree.is_folded(id) {
                tree.branch(id)
            } else {
                vec![id]
            }
        })
        .filter(|&id| reloadable(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::TabTree;
    use super::{ReloadQueue, reload_targets};
    use crate::tabs::Placement;

    #[test]
    fn bulk_reload_includes_folded_descendants_but_not_expanded_children() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::PanelEnd);
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.fold(1);
        let internal = 4;
        let targets = reload_targets(&tree, &[1, 5], |id| id != internal);
        assert_eq!(targets, [1, 2, 3, 5]);
    }

    #[test]
    fn reload_slots_wait_for_completion_and_do_not_duplicate_requests() {
        let mut queue = ReloadQueue::default();
        queue.enqueue([31, 32, 33, 31, 34]);
        assert_eq!(queue.fill_slots(2), [31, 32]);
        assert!(!queue.is_pending(31));
        assert!(queue.is_pending(33));
        assert_eq!(queue.progress(), "0 of 4 complete");
        assert!(!queue.observe_loading(31, false));
        assert!(queue.fill_slots(2).is_empty());
        assert!(!queue.observe_loading(31, true));
        assert!(queue.observe_loading(31, false));
        assert_eq!(queue.fill_slots(2), [33]);
        assert!(!queue.is_pending(33));
        queue.enqueue([33, 35]);
        assert_eq!(queue.progress(), "1 of 5 complete");
        assert!(queue.forget(32));
        assert_eq!(queue.fill_slots(2), [34]);
    }

    #[test]
    fn progress_restarts_only_after_every_queued_reload_finishes() {
        let mut queue = ReloadQueue::default();
        let finish = |queue: &mut ReloadQueue, id| {
            queue.observe_loading(id, true);
            assert!(queue.observe_loading(id, false));
        };
        queue.enqueue([41, 42]);
        assert_eq!(queue.fill_slots(2), [41, 42]);
        finish(&mut queue, 41);
        queue.enqueue([43]);
        assert_eq!(queue.progress(), "1 of 3 complete");
        assert_eq!(queue.fill_slots(2), [43]);
        finish(&mut queue, 42);
        finish(&mut queue, 43);
        assert_eq!(queue.progress(), "3 of 3 complete");
        queue.enqueue([44]);
        assert_eq!(queue.progress(), "0 of 1 complete");
    }
}
