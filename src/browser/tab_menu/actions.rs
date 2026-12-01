use std::cmp::Ordering;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Action, CopyField, SortKey};
use crate::browser::copy_tabs::{TITLES, URLS};
use crate::browser::{Browser, TabState, is_internal_url, style};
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
            Action::Undo => self.undo_close(window, cx),
            Action::Mute(muted) => self.mute_tabs(ids, muted, cx),
            Action::Reload => self.reload_tabs(ids, window, cx),
            Action::Bookmark => self.bookmark_tabs(ids, window, cx),
            Action::SavePanelBookmarks(panel, convert) => self.start_save_bookmark_panel(
                super::super::bookmarks_panel::SaveBookmarkPanel { panel, convert },
                window,
                cx,
            ),
            Action::RestorePanelBookmarks(panel) => {
                self.start_restore_bookmark_panel(panel, window, cx)
            }
            Action::LinkPanelBookmarks(panel) => {
                self.choose_linked_bookmark_folder(panel, window, cx)
            }
            Action::UnlinkPanelBookmarks(panel) => {
                self.link_bookmark_folder(panel, None, window, cx)
            }
            Action::Move(panel) => self.move_menu_tabs(ids, panel, window, cx),
            Action::MoveToNewPanel => self.create_panel_popup(ids.to_vec(), window, cx),
            Action::NewPanel => self.create_panel_popup(Vec::new(), window, cx),
            Action::EditPanel(panel) => self.edit_panel_popup(panel, window, cx),
            Action::RemovePanel(panel) => self.remove_panel_popup(panel, window, cx),
            Action::MoveToNewWindow => self.move_tabs_to_new_window(ids, window, cx),
            Action::ChooseWindow => self.open_window_picker(ids, window, cx),
            Action::SetContainer(destination) => {
                self.reopen_menu_tabs(ids, destination, window, cx)
            }
            Action::CopyInContainer(destination) => {
                self.copy_tabs_to_container(ids, destination, window, cx)
            }
            Action::ConfigureSite => {
                if let Some(&id) = ids.first() {
                    self.open_site_editor(id, window, cx);
                }
            }
            Action::NewInContainer(_)
            | Action::CreateContainer
            | Action::ManageContainers
            | Action::ManageShortcuts
            | Action::CreateAuxiliary(_)
            | Action::EditAuxiliary
            | Action::HideAuxiliary
            | Action::RemoveAuxiliary => unreachable!("not a tab menu action"),
            Action::Color(color) => self.color_tabs(ids, color),
            Action::Sort(key, reverse) => self.sort_tabs(ids, key, reverse),
            Action::Pin(pinned) => {
                self.pin_tabs(ids, pinned);
                self.fill_empty_panels(window, cx);
            }
            Action::Duplicate => self.duplicate_tabs(ids, window, cx),
            Action::Unload => self.unload_tabs(ids, window, cx),
            Action::Copy(field) => self.copy_tabs(ids, field, cx),
            Action::EditTitle => self.start_title_edit(ids, window, cx),
            Action::Group => self.group_tabs(ids, true, window, cx),
            Action::Flatten => self.tree.flatten(ids),
            Action::Close => self.close_menu_tabs(ids, window, cx),
            Action::SelectAll(panel) => self.select_all_panel_tabs(panel, window, cx),
            Action::Collapse(panel) => self.tree.collapse_inactive(panel, self.active),
            Action::CloseDuplicates => self.close_panel_duplicates(ids, window, cx),
            Action::HidePanel(panel) => self.hide_nav_panel(panel, window, cx),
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

    fn move_menu_tabs(
        &mut self,
        ids: &[TabId],
        panel: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in self.tree.branch_roots(ids) {
            self.move_tab_to_panel(id, panel, window, cx);
        }
        self.selection.clear();
    }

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

    fn sort_tabs(&mut self, ids: &[TabId], key: SortKey, reverse: bool) {
        let tabs = &self.tabs;
        let groups_first = self.prefs.borrow().bool("tabs.sort_groups_first");
        self.tree.sort_branches(ids, |left, right| {
            compare_tabs(&tabs[&left], &tabs[&right], key, reverse, groups_first)
        });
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

    pub(super) fn reload_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            if !self.is_internal_tab(id) && !self.wake_tab(id, window, cx) {
                self.engine.send(Command::Reload(id));
            }
        }
    }

    fn copy_tabs(&self, ids: &[TabId], field: CopyField, cx: &mut Context<Self>) {
        let template = match field {
            CopyField::Url => URLS,
            CopyField::Title => TITLES,
        };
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

    pub(in crate::browser) fn group_tabs(
        &mut self,
        ids: &[TabId],
        activate: bool,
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
        for id in roots {
            self.tree.move_branch(id, target);
        }
        self.load_tab_url(group, GROUP_URL, window, cx);
        if activate {
            self.select_tab(group, window, cx);
        }
        self.selection.clear();
    }

    pub(in crate::browser) fn render_group_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let vars = super::super::appearance::variables::StyleVariables::read(
            self.prefs.borrow().str("sidebar.group_style_variables"),
        );
        v_flex()
            .id("tab-group-page")
            .track_focus(&self.group_focus)
            .size_full()
            .overflow_y_scroll()
            .bg(vars.frame_bg.unwrap_or_else(style::frame_bg))
            .text_color(vars.frame_fg.unwrap_or_else(style::toolbar_fg))
            .p_6()
            .gap_2()
            .child(
                div()
                    .text_xl()
                    .when_some(vars.toolbar_bg, |title, bg| title.bg(bg))
                    .when_some(vars.toolbar_fg, |title, fg| title.text_color(fg))
                    .child("Tab group"),
            )
            .children(
                self.tabs
                    .get(&self.active)
                    .filter(|tab| tab.display_title().as_ref() != "Tab group")
                    .map(|tab| tab.display_title().clone()),
            )
            .children(
                self.tree
                    .children(self.active)
                    .filter_map(|id| self.render_group_child(id, &vars, cx)),
            )
    }

    fn render_group_child(
        &self,
        id: TabId,
        vars: &super::super::appearance::variables::StyleVariables,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let state = self.tabs.get(&id)?;
        let hover_bg = vars.active_bg.unwrap_or_else(style::hover_overlay);
        let hover_fg = vars.active_fg;
        Some(
            div()
                .id(("group-child", id as usize))
                .px_3()
                .py_2()
                .rounded(px(style::RADIUS))
                .child(state.display_title().clone())
                .hover(move |row| {
                    let row = row.bg(hover_bg);
                    match hover_fg {
                        Some(fg) => row.text_color(fg),
                        None => row,
                    }
                })
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx))),
        )
    }

    pub(in crate::browser) fn load_tab_url(
        &mut self,
        id: TabId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let url = url.to_owned();
        let request = match container {
            Some(container) => Command::LoadInContainer {
                tab,
                container: Some(container),
                url,
            },
            None => Command::Load { tab, url },
        };
        self.engine.send(request);
    }
}

fn compare_tabs(
    left: &TabState,
    right: &TabState,
    key: SortKey,
    reverse: bool,
    groups_first: bool,
) -> Ordering {
    let group_order = (right.url == GROUP_URL).cmp(&(left.url == GROUP_URL));
    if groups_first && group_order != Ordering::Equal {
        return group_order;
    }
    let order = match key {
        SortKey::Title => left
            .display_title()
            .to_lowercase()
            .cmp(&right.display_title().to_lowercase()),
        SortKey::Url => left.url.cmp(&right.url),
        SortKey::AccessTime => left.accessed.cmp(&right.accessed),
    };
    if reverse { order.reverse() } else { order }
}
