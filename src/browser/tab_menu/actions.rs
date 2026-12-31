use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use super::{Action, CopyField};
use crate::browser::copy_tabs::{TITLES, URLS};
use crate::browser::{Browser, TabState, is_internal_url};
use crate::containers::ContainerId;
use crate::engine::{Command, TabId};
use crate::tabs::{Drop, Placement, TabPosition};

pub(in crate::browser) const GROUP_URL: &str = "about:group";

pub(in crate::browser) struct TitleEdit {
    tab: TabId,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl TabState {
    pub(in crate::browser) fn display_title(&self) -> &SharedString {
        self.custom_title.as_ref().unwrap_or(&self.title)
    }
}

impl Browser {
    pub(in crate::browser) fn apply_tab_action(
        &mut self,
        action: Action,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_content(window, cx);
        match action {
            Action::Undo => self.undo_close_tab(window, cx),
            Action::Mute(muted) => self.mute_tabs(ids, muted, cx),
            Action::Reload => self.reload_tabs(ids, window, cx),
            #[cfg(feature = "bookmarks")]
            Action::Bookmark => self.bookmark_tabs(ids, window, cx),
            #[cfg(feature = "bookmarks")]
            Action::SavePanelBookmarks(panel, convert) => self.start_save_bookmark_panel(
                super::super::bookmarks_panel::SaveBookmarkPanel {
                    panel,
                    convert,
                    hide: false,
                    choose_location: false,
                },
                window,
                cx,
            ),
            #[cfg(feature = "bookmarks")]
            Action::SavePanelBookmarksAt(panel) => self.start_save_bookmark_panel(
                super::super::bookmarks_panel::SaveBookmarkPanel {
                    panel,
                    convert: false,
                    hide: false,
                    choose_location: true,
                },
                window,
                cx,
            ),
            #[cfg(feature = "bookmarks")]
            Action::RestorePanelBookmarks(panel) => {
                self.start_restore_bookmark_panel(panel, window, cx)
            }
            #[cfg(feature = "bookmarks")]
            Action::LinkPanelBookmarks(panel) => {
                self.choose_linked_bookmark_folder(panel, window, cx)
            }
            #[cfg(feature = "bookmarks")]
            Action::UnlinkPanelBookmarks(panel) => {
                self.link_bookmark_folder(panel, None, window, cx)
            }
            #[cfg(feature = "panels")]
            Action::Move(panel) => self.move_menu_tabs(ids, panel, window, cx),
            #[cfg(feature = "panels")]
            Action::MoveToNewPanel => self.create_panel_popup(ids.to_vec(), window, cx),
            #[cfg(feature = "panels")]
            Action::NewPanel => self.create_panel_popup(Vec::new(), window, cx),
            #[cfg(feature = "panels")]
            Action::EditPanel(panel) => self.open_panel_settings_window(
                super::super::panel_manager::PanelSettingsTarget::Tabs(panel),
                window,
                cx,
            ),
            #[cfg(feature = "panels")]
            Action::EditPanelInSidebar(panel) => self.edit_panel_popup(panel, window, cx),
            #[cfg(feature = "panels")]
            Action::RemovePanel(panel) => self.remove_panel_popup(panel, window, cx),
            Action::MoveToNewWindow => self.move_tabs_to_new_window(ids, cx),
            Action::ChooseWindow => self.open_window_picker(
                ids,
                super::super::window_picker::WindowPick::Move,
                window,
                cx,
            ),
            Action::ReopenInNewWindow => {
                self.reopen_tabs_in_new_window(ids, self.opposite_window_start(), cx)
            }
            Action::CopyInWindow => self.open_window_picker(
                ids,
                super::super::window_picker::WindowPick::Copy,
                window,
                cx,
            ),
            Action::ReopenInWindow => self.open_window_picker(
                ids,
                super::super::window_picker::WindowPick::Reopen,
                window,
                cx,
            ),
            #[cfg(feature = "containers")]
            Action::ReopenInNewContainer => self.edit_container_for_reopen(ids, window, cx),
            #[cfg(feature = "containers")]
            Action::SetContainer(destination) => {
                self.reopen_menu_tabs(ids, destination, window, cx)
            }
            #[cfg(feature = "containers")]
            Action::CopyInContainer(destination) => {
                self.copy_tabs_to_container(ids, destination, window, cx)
            }
            #[cfg(feature = "panels")]
            Action::ConfigureSite(tab) => self.open_site_editor(tab, window, cx),
            Action::PageItem { .. } | Action::PageBack | Action::PageForward => {
                unreachable!("not a tab menu action")
            }
            #[cfg(feature = "panels")]
            Action::ManageShortcuts
            | Action::CreateAuxiliary(_)
            | Action::EditAuxiliary
            | Action::HideAuxiliary
            | Action::RemoveAuxiliary => unreachable!("not a tab menu action"),
            #[cfg(feature = "containers")]
            Action::NewInContainer(_) | Action::CreateContainer | Action::ManageContainers => {
                unreachable!("not a tab menu action")
            }
            Action::Color(color) => self.color_tabs(ids, color),
            Action::Sort(key, reverse) => self.sort_tabs(ids, key, reverse, false),
            Action::SortTree(key, reverse) => self.sort_tabs(ids, key, reverse, true),
            Action::Pin(pinned) => {
                self.pin_tabs(ids, pinned);
                self.refresh_idle_sleep_tabs(ids.iter().copied(), cx);
                self.fill_empty_panels(window, cx);
            }
            Action::ReopenWithEngine { osso } => self.reopen_with_engine(ids, osso, window, cx),
            Action::KeepLoaded(enabled) => self.set_keep_loaded(ids, enabled, window, cx),
            Action::Duplicate => self.duplicate_tabs(ids, window, cx),
            Action::Unload => self.unload_tabs(ids, window, cx),
            #[cfg(feature = "panels")]
            Action::UnloadBulk => self.unload_tabs_in_bulk(ids, window, cx),
            Action::Copy(field) => self.copy_tabs(ids, field, cx),
            Action::EditTitle => self.start_title_edit(ids, window, cx),
            Action::Group => self.group_tabs(ids, false, window, cx),
            Action::Flatten => self.tree.flatten(ids),
            Action::Close => self.close_menu_tabs(ids, window, cx),
            #[cfg(feature = "panels")]
            Action::SelectAll(panel) => self.select_all_panel_tabs(panel, window, cx),
            #[cfg(feature = "panels")]
            Action::Collapse(panel) => self.collapse_tab_branches(panel, cx),
            Action::CloseDuplicates => self.close_panel_duplicates(ids, window, cx),
            #[cfg(feature = "panels")]
            Action::HidePanel(panel) => self.hide_nav_panel(panel, window, cx),
            Action::EditMenu(pref) => self.edit_menu_layout(pref, window, cx),
            Action::CopyTemplate(template) => self.copy_tab_text(ids, &template, cx),
            Action::ClearSiteCookies => self.clear_tab_cookies(ids),
            Action::Paste(panel) => self.paste_tabs(ids, panel, window, cx),
            Action::Related(target) => self.run_related_tab_action(ids, target, window, cx),
        }
        self.session_changed(cx);
    }

    pub(in crate::browser) fn open_menu_tab(
        &mut self,
        position: TabPosition,
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let id = self.engine.allocate_tab_id();
        let surface = self.add_tab(id, position.panel, Placement::PanelEnd, window, cx)?;
        self.tree.place_tab(id, position);
        self.refresh_idle_sleep_tabs([id], cx);
        self.update_tab(id, |state| state.container = container.clone());
        self.queue_view_open(id, container, surface);
        Some(id)
    }

    fn pin_tabs(&mut self, ids: &[TabId], pinned: bool) {
        // Unpin inserts at the panel start, so visit the selected tiles in reverse.
        if pinned {
            ids.iter().for_each(|&id| self.tree.set_pinned(id, true));
        } else {
            ids.iter()
                .rev()
                .for_each(|&id| self.tree.set_pinned(id, false));
        }
        self.selection.clear();
    }

    #[cfg(feature = "panels")]
    fn move_menu_tabs(
        &mut self,
        ids: &[TabId],
        panel: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.tree.command_move_ids(ids);
        let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        let moved = self
            .tree
            .move_numbered_command_tabs(&items, panel, local_pins);
        self.selection.clear();
        self.refresh_idle_sleep_tabs(moved.iter().copied(), cx);
        if !moved.contains(&self.active) {
            self.fill_empty_panels(window, cx);
            return;
        }
        let follow = self.prefs.borrow().bool("tabs.follow_active_after_move");
        if follow && self.tree.is_pinned(self.active) {
            let from = self.sidebar_destination();
            self.show_activated_tab_panel(panel);
            self.sidebar_panel_changed(from, window, cx);
        }
        self.finish_tab_move(self.active, window, cx);
    }

    #[cfg(feature = "containers")]
    pub(in crate::browser) fn reopen_menu_tabs(
        &mut self,
        ids: &[TabId],
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &tab in ids {
            if self.is_internal_tab(tab) {
                continue;
            }
            if !self.set_unopened_container(tab, container.clone(), cx) {
                self.engine
                    .send(Command::SetContainer(tab, container.clone()));
            }
            self.wake_tab(tab, window, cx);
        }
    }

    #[cfg(feature = "containers")]
    fn copy_tabs_to_container(
        &mut self,
        ids: &[TabId],
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut last = None;
        for &id in ids {
            if self.is_internal_tab(id) {
                continue;
            }
            let Some(panel) = self.tree.panel(id) else {
                continue;
            };
            let url = self.tabs[&id].url.clone();
            if let Some(copy) = self.create_web_tab_in(
                panel,
                Placement::AfterOpenerBranch(id),
                container.clone(),
                window,
                cx,
            ) {
                self.load_tab_url(copy, &url, window, cx);
                last = Some(copy);
            }
        }
        if let Some(copy) = last {
            self.select_tab(copy, window, cx);
        }
    }

    fn color_tabs(&mut self, ids: &[TabId], color: Option<u32>) {
        for &id in ids {
            self.update_tab(id, |state| state.color = color);
        }
    }

    pub(in crate::browser) fn mute_tabs(
        &mut self,
        ids: &[TabId],
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            self.set_tab_muted(id, muted, cx);
        }
    }

    fn copy_tabs(&self, ids: &[TabId], field: CopyField, cx: &mut Context<Self>) {
        let template = match field {
            CopyField::Url => URLS,
            CopyField::Title => TITLES,
        };
        self.copy_tab_text(ids, template, cx);
    }

    fn copy_tab_text(&self, ids: &[TabId], template: &str, cx: &mut Context<Self>) {
        let text = self.format_copy(ids, template);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn start_title_edit(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let Some((&tab, rest)) = ids.split_first() else {
            return;
        };
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let title = state.display_title().clone();
        let input = cx.new(|cx| InputState::new(window, cx));
        let rest = rest.to_vec();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_title_edit(&rest, window, cx);
                }
            },
        );
        self.title_edit = Some(TitleEdit {
            tab,
            input: input.clone(),
            _subscription: subscription,
        });
        input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn save_title_edit(&mut self, rest: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.title_edit.take() else {
            return;
        };
        let value = edit.input.read(cx).value();
        let title = (!value.trim().is_empty()).then(|| SharedString::from(value.trim().to_owned()));
        for tab in std::iter::once(edit.tab).chain(rest.iter().copied()) {
            self.update_tab(tab, |state| state.custom_title = title.clone());
        }
        self.focus_content(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(in crate::browser) fn render_title_edit(&self, id: TabId) -> Option<Input> {
        let editor = self.title_edit.as_ref().filter(|edit| edit.tab == id)?;
        Some(
            Input::new(&editor.input)
                .xsmall()
                .appearance(false)
                .h_full(),
        )
    }

    pub(in crate::browser) fn create_tab_group(
        &mut self,
        ids: &[TabId],
        activate: bool,
        title: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let roots = self.tree.branch_roots(ids);
        let Some(&first) = roots.first() else { return };
        let Some(position) = self.tree.position(first) else {
            return;
        };
        let Some(container) = self.tabs.get(&first).map(|state| state.container.clone()) else {
            return;
        };
        let Some(group) = self.open_menu_tab(position, container, window, cx) else {
            return;
        };
        let target = Drop {
            panel: position.panel,
            parent: Some(group),
            before: None,
        };
        for &id in &roots {
            self.tree.move_branch(id, target);
        }
        self.refresh_idle_sleep_tabs(roots, cx);
        self.load_tab_url(group, GROUP_URL, window, cx);
        self.update_tab(group, |state| state.custom_title = title);
        if activate {
            self.select_tab(group, window, cx);
        }
        self.selection.clear();
    }

    pub(in crate::browser) fn load_tab_url(
        &mut self,
        id: TabId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tab(id, |state| state.site_connection = Default::default());
        if is_internal_url(url) {
            let title = if url == GROUP_URL { "Tab group" } else { url };
            self.update_tab(id, |state| {
                state.title = title.to_owned().into();
                state.favicon = None;
                state.loading = false;
            });
        } else {
            self.queue_tab_navigation(id, url);
        }
        self.update_uri(id, url.to_owned(), window, cx);
    }

    fn queue_tab_navigation(&mut self, tab: TabId, url: &str) {
        let container = if url.starts_with("http://") || url.starts_with("https://") {
            self.tabs
                .get_mut(&tab)
                .and_then(|tab| tab.first_request_container.take())
        } else {
            None
        };
        #[cfg(not(feature = "containers"))]
        let _ = &container;
        let url = url.to_owned();
        #[cfg(feature = "containers")]
        let request = match container {
            Some(container) => Command::LoadInContainer {
                tab,
                container: Some(container),
                url,
            },
            None => Command::Load { tab, url },
        };
        #[cfg(not(feature = "containers"))]
        let request = Command::Load { tab, url };
        self.engine.send(request);
    }
}
