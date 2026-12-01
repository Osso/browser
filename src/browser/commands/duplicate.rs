use super::*;

impl Browser {
    pub(in crate::browser) fn duplicate_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources = if self.sidebar_search.needle().is_some() {
            ids.to_vec()
        } else {
            self.tree.window_move_ids(ids)
        };
        self.duplicate_exact_tabs(&sources, window, cx);
    }

    pub(super) fn duplicate_exact_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<_> = self
            .tree
            .ordered_ids()
            .filter(|id| ids.contains(id))
            .collect();
        let mut duplicates = HashMap::new();
        let activate = matches!(sources.as_slice(), [source] if !self.is_unloaded(*source));
        for source in sources {
            self.duplicate_branch_row(source, &mut duplicates, window, cx);
        }
        self.copy_duplicate_folds(&duplicates);
        if activate && let Some(&id) = duplicates.values().next() {
            self.reveal_and_activate(id, window, cx);
        }
    }

    fn copy_duplicate_folds(&mut self, duplicates: &HashMap<TabId, TabId>) {
        for (&source, &copy) in duplicates {
            let folded = self.tree.is_folded(source);
            self.tree.set_folded(copy, folded);
        }
    }

    fn duplicate_branch_row(
        &mut self,
        source: TabId,
        duplicates: &mut HashMap<TabId, TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let copied_ancestor = self
            .tree
            .ancestors(source)
            .find_map(|id| duplicates.get(&id).copied());
        let duplicate = if self.tree.is_pinned(source) {
            let placement = self.duplicate_pinned_placement();
            self.duplicate_at_placement(source, self.active_panel, placement, window, cx)
        } else if let Some(parent) = copied_ancestor {
            self.duplicate_under(source, parent, window, cx)
        } else {
            self.duplicate_at_sibling(source, window, cx)
        };
        if let Some(id) = duplicate {
            duplicates.insert(source, id);
        }
    }

    fn duplicate_pinned_placement(&self) -> Placement {
        if self.prefs.borrow().str("tabs.move_new_tab_pin") == "end" {
            Placement::PanelEnd
        } else {
            Placement::PanelStart
        }
    }

    fn duplicate_at_sibling(
        &mut self,
        source: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let container = self.tabs.get(&source)?.container.clone();
        let position = self.tree.position(source)?.after();
        let id = self.open_menu_tab(position, container, window, cx)?;
        self.copy_tab_document(source, id, window, cx);
        Some(id)
    }

    fn copy_tab_document(
        &mut self,
        source: TabId,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(&source) else {
            return;
        };
        let url = tab.url.clone();
        let saved_history = tab.session_history.clone();
        let custom_title = tab.custom_title.clone();
        self.update_tab(id, |tab| tab.custom_title = custom_title);
        if super::super::is_internal_url(&url) {
            self.load_tab_url(id, &url, window, cx);
        } else if !url.is_empty() {
            self.update_uri(id, url.clone(), window, cx);
            self.engine.send(Command::CopyNavigation {
                from: source,
                to: id,
                url,
                saved_history,
            });
        }
    }

    pub(in crate::browser) fn duplicate_tab(
        &mut self,
        source: TabId,
        as_child: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !as_child || self.tree.is_pinned(source) {
            self.duplicate_tabs(&[source], window, cx);
            return;
        }
        let duplicate = self.duplicate_under(source, source, window, cx);
        if let Some(id) = duplicate.filter(|_| !self.is_unloaded(source)) {
            self.reveal_and_activate(id, window, cx);
        }
    }

    fn duplicate_under(
        &mut self,
        source: TabId,
        parent: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let panel = self.tree.panel(parent)?;
        self.duplicate_at_placement(source, panel, Placement::LastChildOf(parent), window, cx)
    }

    fn duplicate_at_placement(
        &mut self,
        source: TabId,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let container = self.tabs.get(&source)?.container.clone();
        let id = self.engine.allocate_tab_id();
        let surface = self.add_tab(id, panel, placement, window, cx)?;
        self.queue_view_open(id, container, surface);
        self.copy_tab_document(source, id, window, cx);
        Some(id)
    }
}
