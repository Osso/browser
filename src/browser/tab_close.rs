use super::*;
use crate::settings::TabSettings;
use crate::tabs::ClosePlan;

pub(super) const GROUP_URL: &str = "about:tab-group";

pub(super) struct PendingClose {
    root: TabId,
    doomed: Vec<TabId>,
    pointer: bool,
}

impl Browser {
    pub(super) fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.request_tab_close(id, false, window, cx);
    }

    pub(super) fn close_tab_from_pointer(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_tab_close(id, true, window, cx);
    }

    fn request_tab_close(
        &mut self,
        id: TabId,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = self.plan_tab_close(id) else {
            return;
        };
        let warning = TabSettings(&self.prefs.borrow()).close_warning();
        if plan.requires_confirmation(warning) {
            self.pending_close = Some(PendingClose {
                root: id,
                doomed: plan.doomed,
                pointer,
            });
            cx.notify();
            return;
        }
        self.pending_close = None;
        self.apply_tab_close(id, plan, pointer, window, cx);
    }

    fn plan_tab_close(&self, id: TabId) -> Option<ClosePlan> {
        let policy = TabSettings(&self.prefs.borrow()).close_policy();
        let plan = self.tree.plan_close(id, policy)?;
        (plan.doomed.len() < self.tabs.len()).then_some(plan)
    }

    fn apply_tab_close(
        &mut self,
        id: TabId,
        plan: ClosePlan,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.should_group_close(id, &plan, pointer) {
            self.replace_closed_parent_with_group(id, window, cx);
            return;
        }
        let next = plan.successor;
        for tab in self.tree.remove(plan) {
            self.remove_tab_surface(tab, cx);
        }
        if let Some(next) = next.filter(|_| !self.tabs.contains_key(&self.active)) {
            self.select_tab(next, window, cx);
        }
        cx.notify();
    }

    fn should_group_close(&self, id: TabId, plan: &ClosePlan, pointer: bool) -> bool {
        let prefs = self.prefs.borrow();
        let group_enabled = prefs.bool("tabs.auto_group_on_close");
        let allowed_source = pointer || !prefs.bool("tabs.auto_group_on_close_mouse_only");
        let allowed_depth =
            self.tree.parent(id).is_none() || !prefs.bool("tabs.auto_group_on_close_root_only");
        let is_group = self.tabs.get(&id).is_some_and(|tab| tab.url == GROUP_URL);
        let expanded_parent = plan.leaves_children() && !self.tree.is_folded(id);
        group_enabled && expanded_parent && allowed_source && allowed_depth && !is_group
    }

    fn replace_closed_parent_with_group(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.engine.allocate_tab_id();
        let surface = self.page.update(cx, |page, _| page.add_tab(group, window));
        let surface = match surface {
            Ok(surface) => surface,
            Err(error) => {
                self.engine_error = Some(format!("tab group surface: {error:#}"));
                cx.notify();
                return;
            }
        };
        self.install_tab_group(id, group, surface, cx);
        if self.active == id {
            self.select_tab(group, window, cx);
        }
        cx.notify();
    }

    fn install_tab_group(
        &mut self,
        id: TabId,
        group: TabId,
        surface: crate::presenter::WaylandObject,
        cx: &mut Context<Self>,
    ) {
        let title = self.tabs[&id].title.clone();
        self.tabs.insert(
            group,
            TabState {
                title,
                url: GROUP_URL.into(),
                ..TabState::default()
            },
        );
        self.tree.replace_parent(id, group);
        for recent in self.panel_tabs.values_mut().filter(|recent| **recent == id) {
            *recent = group;
        }
        self.engine.send(Command::Open {
            tab: group,
            container: None,
            surface,
        });
        self.remove_tab_surface(id, cx);
    }

    fn remove_tab_surface(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.tabs.remove(&id);
        self.panel_tabs.retain(|_, tab| *tab != id);
        self.engine.send(Command::Close(id));
        self.page.update(cx, |page, _| page.remove_tab(id));
    }

    fn confirm_tab_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_close.take() else {
            return;
        };
        cx.notify();
        let Some(plan) = self.plan_tab_close(pending.root) else {
            return;
        };
        if plan.doomed == pending.doomed {
            self.apply_tab_close(pending.root, plan, pending.pointer, window, cx);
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
                .bg(style::toolbar_bg())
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

    pub(super) fn render_tab_group(&self, cx: &mut Context<Self>) -> Div {
        let title = self.tabs[&self.active].title.clone();
        let ids = self.tree.branch(self.active);
        v_flex()
            .size_full()
            .overflow_hidden()
            .p_4()
            .gap_2()
            .child(div().text_xl().child(title))
            .child("Tab group")
            .child(self.render_group_members(&ids[1..], cx))
    }

    fn render_group_members(&self, ids: &[TabId], cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("group-tabs")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(ids.iter().filter_map(|id| {
                let id = *id;
                let title = self.tabs.get(&id)?.title.clone();
                Some(
                    Button::new(("group-member", id as usize))
                        .label(title)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx)),
                        ),
                )
            }))
    }
}
