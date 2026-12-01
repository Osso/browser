use super::*;

impl Browser {
    pub(in crate::browser) fn step_panel(
        &mut self,
        direction: Direction,
        shown_only: bool,
        cyclic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.sidebar_destination();
        let mut panels = self.cycling_panels(shown_only);
        if !shown_only || !matches!(current, Destination::Tabs(_)) {
            panels.extend(self.auxiliary_destinations());
        }
        if let Some(next) = adjacent_destination(&panels, current, direction, cyclic) {
            self.activate_destination(next, window, cx);
        }
    }

    fn cycling_panels(&self, shown_only: bool) -> Vec<Destination> {
        let shown = self.visible_nav_panels();
        let skip_empty = self.prefs.borrow().bool("sidebar.skip_empty_panels");
        let candidates = self.panel_ids().into_iter().filter(|&panel| {
            let skip =
                self.panel(panel).skip_on_switching || (skip_empty && self.tree.count(panel) == 0);
            panel == self.active_panel || !skip
        });
        let (mut visible, hidden): (Vec<_>, Vec<_>) = candidates.partition(|id| shown.contains(id));
        visible.extend(
            hidden
                .into_iter()
                .filter(|&id| !shown_only || id == self.active_panel),
        );
        visible.into_iter().map(Destination::Tabs).collect()
    }

    pub(super) fn loop_panels(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown_only = self
            .prefs
            .borrow()
            .bool("keybindings.loopPanelsIgnoreHidden");
        self.step_panel(direction, shown_only, true, window, cx);
    }

    pub(in crate::browser) fn scroll_panel(&self, direction: Direction, cx: &mut Context<Self>) {
        match self.sidebar_destination() {
            Destination::Tabs(_) => self.scroll_tab_list(direction),
            Destination::Bookmarks => self.scroll_bookmarks(direction),
            Destination::History => self.history_panel.update(cx, |history, cx| {
                history.scroll_to_edge(direction, cx);
            }),
        }
        cx.notify();
    }

    pub(in crate::browser) fn shown_tab_list(&self) -> &ListState {
        if self.sidebar_search.needle().is_some() {
            &self.sidebar_search.tab_list
        } else {
            &self.commands.scroll
        }
    }

    fn scroll_tab_list(&self, direction: Direction) {
        let list = self.shown_tab_list();
        match direction {
            Direction::Previous => list.scroll_to(ListOffset::default()),
            Direction::Next => list.scroll_to_end(),
        }
    }

    fn scroll_bookmarks(&self, direction: Direction) {
        let scroll = self.bookmark_scroll_handle();
        let y = match direction {
            Direction::Previous => px(0.),
            Direction::Next => -scroll.max_offset().y,
        };
        scroll.set_offset(point(px(0.), y));
    }

    pub(super) fn open_panel_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let destination = self
            .selected_destination()
            .unwrap_or(self.sidebar_destination());
        if let Destination::Tabs(panel) = destination {
            self.reset_sidebar_selection(cx);
            self.edit_panel_popup(panel, window, cx);
        }
    }
}
