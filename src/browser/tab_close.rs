use gpui_widgets::{Button, Metal as _, Palette};

use std::collections::HashSet;

use super::*;
use crate::tabs::{CloseChildren, ClosePlan, ClosePolicy, CloseWarning, Successor};

pub(super) struct PendingClose {
    roots: Vec<TabId>,
    doomed: HashSet<TabId>,
    children: Option<CloseChildren>,
    pointer: bool,
}

impl PendingClose {
    fn requires_confirmation(
        &self,
        tree: &TabTree,
        policy: ClosePolicy,
        warning: CloseWarning,
    ) -> bool {
        if let [root] = self.roots.as_slice() {
            return tree
                .plan_close(*root, policy)
                .is_some_and(|plan| plan.requires_confirmation(warning));
        }
        match warning {
            CloseWarning::Any => true,
            CloseWarning::Hidden => self.doomed.iter().any(|id| tree.is_hidden(*id)),
            CloseWarning::None => false,
        }
    }
}

impl Browser {
    pub(super) fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.request_tab_close(&[id], None, false, window, cx);
    }

    /// Keeps the children, also if the settings close them with their parent.
    pub(super) fn close_tab_only(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(&[id], Some(CloseChildren::None), false, window, cx);
    }

    pub(super) fn close_tab_from_pointer(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(&[id], None, true, window, cx);
    }

    pub(super) fn close_menu_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(ids, None, false, window, cx);
    }

    pub(super) fn close_branches(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(ids, Some(CloseChildren::All), true, window, cx);
    }

    pub(super) fn close_tabs_without_children(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(ids, Some(CloseChildren::None), false, window, cx);
    }

    #[cfg(feature = "panels")]
    pub(super) fn close_tabs_for_removed_panel(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let children = Some(CloseChildren::None);
        let policy = self.tab_close_policy(children);
        let Some(pending) = self.plan_close_request(ids, children, false, policy) else {
            return;
        };
        // Removing the panel already required confirmation in the editor.
        self.pending_close = None;
        self.apply_tab_close(pending, policy, window, cx);
    }

    fn plan_close_request(
        &self,
        ids: &[TabId],
        children: Option<CloseChildren>,
        pointer: bool,
        policy: ClosePolicy,
    ) -> Option<PendingClose> {
        let (roots, doomed) = self.tree.close_targets(ids, policy);
        if doomed.is_empty() || doomed.len() >= self.tabs.len() {
            return None;
        }
        Some(PendingClose {
            roots,
            doomed,
            children,
            pointer,
        })
    }

    fn request_tab_close(
        &mut self,
        ids: &[TabId],
        children: Option<CloseChildren>,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let policy = self.tab_close_policy(children);
        let Some(pending) = self.plan_close_request(ids, children, pointer, policy) else {
            return;
        };
        self.pending_close = None;
        let warning = TabSettings(&self.prefs.borrow()).close_warning();
        if pending.requires_confirmation(&self.tree, policy, warning) {
            self.pending_close = Some(pending);
            cx.notify();
            return;
        }
        self.apply_tab_close(pending, policy, window, cx);
    }

    fn tab_close_policy(&self, children: Option<CloseChildren>) -> ClosePolicy {
        let mut policy = TabSettings(&self.prefs.borrow()).close_policy();
        if let Some(children) = children {
            policy.children = children;
        }
        policy
    }

    fn apply_tab_close(
        &mut self,
        pending: PendingClose,
        policy: ClosePolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.successor_for_pending_close(&pending, policy);
        let labels = self.closed_notice_labels(self.tree.ordered_close_ids(&pending.doomed));
        self.record_closed_tabs(&pending.doomed);
        if pending.roots.len() > 1 || pending.children.is_some() {
            self.selection.clear();
        }
        let replacement = self.remove_close_roots(pending, policy, window, cx);
        if !self.private {
            self.show_close_notice(labels, cx);
        }
        if let Some(next) = replacement.or(next) {
            self.select_tab(next, window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn successor_for_pending_close(
        &self,
        pending: &PendingClose,
        policy: ClosePolicy,
    ) -> Option<TabId> {
        if !pending.doomed.contains(&self.active) {
            return None;
        }
        let linked = (!matches!(policy.successor, Successor::Native))
            .then(|| self.linked_close_successor(pending, policy))
            .flatten();
        let prefer_loaded = self
            .prefs
            .borrow()
            .bool("tabs.activate_after_closing_no_discarded");
        linked.or_else(|| {
            self.tree.close_successor_for(
                self.active,
                &pending.doomed,
                policy,
                |id| !prefer_loaded || !self.is_unloaded(id),
                self.previous_panel_tab(self.active, |id| {
                    !pending.doomed.contains(&id) && !self.is_unloaded(id)
                }),
            )
        })
    }

    fn linked_close_successor(&self, pending: &PendingClose, policy: ClosePolicy) -> Option<TabId> {
        let active = (self.active, self.active_panel);
        let is_pinned = |pin| self.tree.is_pinned(pin);
        let kept = |id: &TabId| !pending.doomed.contains(id);
        linked_successor(
            &self.pinned_groups,
            active,
            policy.successor,
            is_pinned,
            kept,
        )
    }

    fn remove_close_roots(
        &mut self,
        pending: PendingClose,
        policy: ClosePolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let mut active_replacement = None;
        for id in pending.roots.into_iter().rev() {
            let Some(plan) = self.tree.plan_close(id, policy) else {
                continue;
            };
            let group =
                pending.children.is_none() && self.should_group_close(id, &plan, pending.pointer);
            if group
                && let Some(replacement) = self.replace_closed_parent_with_group(id, window, cx)
            {
                if id == self.active {
                    active_replacement = Some(replacement);
                }
                continue;
            }
            self.remove_planned_tabs(plan, cx);
        }
        active_replacement
    }

    fn remove_planned_tabs(&mut self, plan: ClosePlan, cx: &mut Context<Self>) {
        for tab in self.tree.remove(plan) {
            self.remove_tab_surface(tab, cx);
        }
    }

    fn should_group_close(&self, id: TabId, plan: &ClosePlan, pointer: bool) -> bool {
        let root = self.tree.parent(id).is_none();
        let expanded_parent = plan.leaves_children() && !self.tree.is_folded(id);
        expanded_parent
            && !self.is_tab_group(id)
            && auto_group_on_close(&self.prefs.borrow(), pointer, root)
    }

    fn replace_closed_parent_with_group(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let group = self.engine.allocate_tab_id();
        let surface = self.page.update(cx, |page, _| page.add_tab(group, window));
        let surface = match surface {
            Ok(surface) => surface,
            Err(error) => {
                self.engine_error = Some(format!("tab group surface: {error:#}"));
                return None;
            }
        };
        self.install_tab_group(id, group, surface, cx);
        Some(group)
    }

    fn install_tab_group(
        &mut self,
        id: TabId,
        group: TabId,
        surface: crate::presenter::WaylandObject,
        cx: &mut Context<Self>,
    ) {
        let title = self.tabs[&id].display_title().clone();
        self.tabs.insert(
            group,
            TabState {
                title,
                url: GROUP_URL.into(),
                background_since: Some(std::time::Instant::now()),
                ..TabState::default()
            },
        );
        self.tree.replace_parent(id, group);
        for recent in self.panel_tabs.values_mut().filter(|recent| **recent == id) {
            *recent = group;
        }
        self.queue_view_open(group, None, surface);
        self.remove_tab_surface(id, cx);
    }

    pub(super) fn remove_tab_surface(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.retire_tab_surface(id, cx);
        self.engine.send(Command::Close(id));
    }

    fn retire_tab_surface(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.cancel_passkey_chooser_for(id);
        self.selection.forget(id);
        self.pinned_groups
            .retain(|&(opener, _), group| opener != id && *group != id);
        self.forget_idle_sleep_tab(id);
        if let Some(tab) = self.tabs.remove(&id) {
            self.row_motion.tab_closed(id, &tab);
        }
        self.schedule_idle_sleep(cx);
        #[cfg(feature = "panels")]
        {
            self.panel_settings.remove(&id);
        }
        self.panel_tabs.retain(|_, tab| *tab != id);
        self.page.update(cx, |page, _| page.remove_tab(id));
    }

    pub(super) fn retire_controlled_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() == 1 {
            self.close_browser_window(window, cx);
            return;
        }
        let children = Some(CloseChildren::None);
        let policy = self.tab_close_policy(children);
        let Some(plan) = self.tree.plan_close(id, policy) else {
            return;
        };
        let next = (id == self.active)
            .then(|| self.tree.successor(id, self.active_panel, |tab| tab != id))
            .flatten();
        self.record_closed_tabs(&HashSet::from([id]));
        self.tree.remove(plan);
        self.retire_tab_surface(id, cx);
        if let Some(next) = next {
            self.select_tab(next, window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn confirm_tab_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_close.take() else {
            return;
        };
        cx.notify();
        let policy = self.tab_close_policy(pending.children);
        let (_, doomed) = self.tree.close_targets(&pending.roots, policy);
        if doomed == pending.doomed && doomed.len() < self.tabs.len() {
            self.apply_tab_close(pending, policy, window, cx);
        }
    }

    pub(super) fn cancel_tab_close(&mut self, cx: &mut Context<Self>) -> bool {
        let cancelled = self.pending_close.take().is_some();
        if cancelled {
            cx.notify();
        }
        cancelled
    }

    pub(super) fn render_tab_close_warning(&self, cx: &mut Context<Self>) -> Option<Div> {
        let close = self.pending_close.as_ref()?;
        Some(
            v_flex()
                .flex_none()
                .p_2()
                .gap_1()
                .plate(&Palette::of(cx))
                .child(format!("Close {} tabs?", close.doomed.len()))
                .child(
                    h_flex()
                        .gap_1()
                        .child(Button::new("cancel-tab-close").label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.cancel_tab_close(cx);
                            }),
                        ))
                        .child(
                            Button::new("confirm-tab-close")
                                .label("Close tabs")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_tab_close(window, cx)
                                })),
                        ),
                ),
        )
    }
}

/// Sidebery's auto-group-on-close prefs: tree mode, the mouse-only and root-only limits.
fn auto_group_on_close(prefs: &Prefs, pointer: bool, root: bool) -> bool {
    prefs.bool("tabs.tree")
        && prefs.bool("tabs.auto_group_on_close")
        && (pointer || !prefs.bool("tabs.auto_group_on_close_mouse_only"))
        && (root || !prefs.bool("tabs.auto_group_on_close_root_only"))
}

/// The tab linked to the closing active tab through a pinned-tab group:
/// closing the group activates its still-pinned tab, and closing the pinned
/// tab in its own panel activates the group when the successor is Next or
/// Previous.
fn linked_successor(
    pinned_groups: &HashMap<(TabId, PanelId), TabId>,
    (active, active_panel): (TabId, PanelId),
    successor: Successor,
    is_pinned: impl Fn(TabId) -> bool,
    kept: impl Fn(&TabId) -> bool,
) -> Option<TabId> {
    let ordered_successor = matches!(successor, Successor::Next | Successor::Previous);
    pinned_groups
        .iter()
        .filter_map(|(&(pin, panel), &group)| {
            if group == active && is_pinned(pin) {
                Some(pin)
            } else if pin == active && panel == active_panel && ordered_successor {
                Some(group)
            } else {
                None
            }
        })
        .find(kept)
}

#[cfg(test)]
mod tests {
    use super::{PendingClose, Successor, auto_group_on_close, linked_successor};
    use crate::prefs::{PrefValue, Prefs};
    use std::collections::HashMap;

    #[test]
    fn closing_a_linked_pin_or_group_activates_its_partner() {
        let groups = HashMap::from([((5, 1), 9)]);
        let pinned = |id| id == 5;
        let next =
            |active, successor| linked_successor(&groups, active, successor, pinned, |_| true);
        assert_eq!(next((9, 1), Successor::Native), Some(5));
        let unpinned = linked_successor(&groups, (9, 1), Successor::Next, |_| false, |_| true);
        assert_eq!(unpinned, None);
        let doomed = linked_successor(&groups, (9, 1), Successor::Next, pinned, |&id| id != 5);
        assert_eq!(doomed, None);
        assert_eq!(next((5, 1), Successor::Next), Some(9));
        assert_eq!(next((5, 1), Successor::Previous), Some(9));
        assert_eq!(next((5, 1), Successor::RecentlyActive), None);
        assert_eq!(next((5, 2), Successor::Next), None);
        assert_eq!(next((7, 1), Successor::Next), None);
    }

    #[test]
    fn auto_group_on_close_honors_tree_mode_and_the_mouse_and_root_limits() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut set = |key: &str, value: bool| prefs.set(key, PrefValue::Bool(value)).unwrap();
        set("tabs.tree", true);
        set("tabs.auto_group_on_close", true);
        set("tabs.auto_group_on_close_mouse_only", false);
        set("tabs.auto_group_on_close_root_only", false);
        let cases = |prefs: &Prefs| {
            [(true, true), (false, true), (true, false), (false, false)]
                .map(|(pointer, root)| auto_group_on_close(prefs, pointer, root))
        };
        if !cfg!(feature = "panels") {
            assert_eq!(cases(&prefs), [false; 4]);
            return;
        }
        assert_eq!(cases(&prefs), [true; 4]);

        prefs
            .set("tabs.auto_group_on_close_mouse_only", PrefValue::Bool(true))
            .unwrap();
        assert_eq!(cases(&prefs), [true, false, true, false]);
        prefs
            .set(
                "tabs.auto_group_on_close_mouse_only",
                PrefValue::Bool(false),
            )
            .unwrap();
        prefs
            .set("tabs.auto_group_on_close_root_only", PrefValue::Bool(true))
            .unwrap();
        assert_eq!(cases(&prefs), [true, true, false, false]);

        for key in ["tabs.tree", "tabs.auto_group_on_close"] {
            prefs.set(key, PrefValue::Bool(false)).unwrap();
            assert_eq!(cases(&prefs), [false; 4], "{key}");
            prefs.set(key, PrefValue::Bool(true)).unwrap();
        }
    }
    use crate::tabs::{CloseChildren, ClosePolicy, CloseWarning, Placement, TabTree};

    #[test]
    fn batch_close_hidden_warning_checks_only_tabs_being_closed() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.insert(4, 0, Placement::PanelEnd);
        tree.fold(1);

        let pending_for = |policy: ClosePolicy| {
            let (roots, doomed) = tree.close_targets(&[1, 3], policy);
            PendingClose {
                roots,
                doomed,
                children: Some(policy.children),
                pointer: false,
            }
        };
        let visible_only = ClosePolicy {
            children: CloseChildren::None,
            ..ClosePolicy::default()
        };
        let visible = pending_for(visible_only);
        assert!(!visible.requires_confirmation(&tree, visible_only, CloseWarning::Hidden));
        assert!(visible.requires_confirmation(&tree, visible_only, CloseWarning::Any));

        let folded = ClosePolicy::default();
        let with_hidden = pending_for(folded);
        assert!(with_hidden.requires_confirmation(&tree, folded, CloseWarning::Hidden));
        assert!(!with_hidden.requires_confirmation(&tree, folded, CloseWarning::None));
    }
}
