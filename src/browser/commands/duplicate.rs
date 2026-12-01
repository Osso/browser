use super::*;
use crate::tabs::TabPosition;

impl Browser {
    pub(in crate::browser) fn duplicate_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut duplicates = HashMap::new();
        let sources = if self.sidebar_search.needle().is_some() {
            ids.to_vec()
        } else {
            self.tree.window_move_ids(ids)
        };
        let activate = sources.len() == 1;
        for source in sources {
            self.duplicate_branch_row(source, &mut duplicates, window, cx);
        }
        if activate && let Some(&id) = duplicates.values().next() {
            self.reveal_and_activate(id, window, cx);
        }
    }

    fn duplicate_branch_row(
        &mut self,
        source: TabId,
        duplicates: &mut HashMap<TabId, TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.tree.position(source) else {
            return;
        };
        let mut position = position.after();
        position.remap_parent(duplicates);
        if let Some(id) = self.duplicate_at(source, position, window, cx) {
            duplicates.insert(source, id);
        }
    }

    fn duplicate_at(
        &mut self,
        source: TabId,
        position: TabPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let container = self.tabs.get(&source)?.container.clone();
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
        let Some(panel) = self.tree.panel(source) else {
            return;
        };
        let container = self.tabs.get(&source).and_then(|tab| tab.container.clone());
        let id = self.engine.allocate_tab_id();
        let Some(surface) = self.add_tab(id, panel, Placement::LastChildOf(source), window, cx)
        else {
            return;
        };
        self.queue_view_open(id, container, surface);
        self.copy_tab_document(source, id, window, cx);
        self.reveal_and_activate(id, window, cx);
    }
}
