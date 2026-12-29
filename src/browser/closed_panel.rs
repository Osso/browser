//! Recently Closed UI and integration with tab creation.

use std::collections::{HashMap, HashSet};

#[cfg(feature = "panels")]
use crate::browser::style::scaled_px;
#[cfg(any(feature = "panels", test))]
use chrono::Local;
#[cfg(feature = "panels")]
use gpui_kit::component::tooltip::Tooltip;
#[cfg(feature = "panels")]
use gpui_kit::component::{h_flex, v_flex};
#[cfg(feature = "panels")]
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[cfg(feature = "panels")]
use super::SidebarView;
#[cfg(feature = "panels")]
use super::sidebar::{DragPreview, SidebarTransfer};
#[cfg(feature = "panels")]
use super::style::{self, SiteIcon, icon, site_icon};
use super::{Browser, TabState, is_internal_url};
use crate::closed_tabs::{CloseEntry, ClosedTab, RestoreScope};
use crate::engine::{Command, RestoredView, TabId};
use crate::presenter::WaylandObject;
use crate::tabs::{Drop, Placement};

pub(super) struct RestoreOptions {
    pub scope: RestoreScope,
    pub activate: bool,
    pub target: Option<Drop>,
}

impl RestoreOptions {
    #[cfg(feature = "panels")]
    fn from_click(modifiers: Modifiers) -> Self {
        let scope = if modifiers.shift {
            RestoreScope::Branch
        } else {
            RestoreScope::Tab
        };
        Self {
            scope,
            activate: !(modifiers.control || modifiers.shift),
            target: None,
        }
    }
}

impl Browser {
    pub(super) fn record_closed_tabs(&mut self, doomed: &HashSet<TabId>) {
        if self.private {
            return;
        }
        let tabs = self
            .tree
            .closed_positions_in_tree_order(doomed)
            .map(|position| {
                let state = &self.tabs[&position.id];
                ClosedTab {
                    position,
                    title: state.display_title().clone(),
                    custom_title: state.custom_title.clone(),
                    url: state.url.clone(),
                    container: state.container.clone(),
                    favicon: state.favicon.clone(),
                    history: state.session_history.clone(),
                    session_storage: state.session_storage.clone(),
                }
            })
            .collect();
        self.closed_tabs.push(CloseEntry {
            #[cfg(any(feature = "panels", test))]
            closed_at: Local::now().timestamp_millis(),
            tabs,
        });
    }

    #[cfg(feature = "panels")]
    pub(super) fn toggle_recently_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hidden_panels_open = false;
        let show = !self.nav_popups.recent_open;
        self.show_sidebar_view(SidebarView::Tabs, window, cx);
        self.nav_popups.recent_open = show;
    }

    pub(super) fn undo_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_newest_close(RestoreScope::Entry, window, cx);
    }

    pub(super) fn undo_close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_newest_close(RestoreScope::Tab, window, cx);
    }

    fn restore_newest_close(
        &mut self,
        scope: RestoreScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let newest = self
            .closed_tabs
            .list()
            .next()
            .and_then(|entry| entry.tabs.first());
        let Some(id) = newest.map(|tab| tab.position.id) else {
            return;
        };
        let options = RestoreOptions {
            scope,
            activate: true,
            target: None,
        };
        self.restore_closed_tabs(id, options, window, cx);
    }

    /// A row stays in the stack until all its requested surfaces exist.
    pub(super) fn restore_closed_tabs(
        &mut self,
        id: TabId,
        options: RestoreOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshots: Vec<_> = self
            .closed_tabs
            .list()
            .find_map(|entry| {
                let selection = entry.selection(id, options.scope);
                (!selection.is_empty()).then(|| selection.to_vec())
            })
            .unwrap_or_default();
        self.restore_snapshots(
            snapshots,
            options.activate.then_some(id),
            options.target,
            window,
            cx,
        );
    }

    pub(super) fn restore_closed_notice(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshots = self.closed_tabs.snapshots_for_ids(ids);
        let activate = snapshots.first().map(|tab| tab.position.id);
        self.restore_snapshots(snapshots, activate, None, window, cx);
    }

    fn restore_snapshots(
        &mut self,
        mut snapshots: Vec<ClosedTab>,
        activate: Option<TabId>,
        target: Option<Drop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if snapshots.is_empty() {
            return;
        }
        let Some(surfaces) = self.allocate_restore_surfaces(snapshots.len(), window, cx) else {
            return;
        };
        for tab in &mut snapshots {
            tab.leave_missing_container(&self.containers);
        }
        let ids = snapshots
            .iter()
            .zip(&surfaces)
            .map(|(tab, (id, _))| (tab.position.id, *id))
            .collect();
        self.reopen_snapshots(snapshots, surfaces, &ids, target);
        self.refresh_idle_sleep_tabs(ids.values().copied(), cx);
        self.closed_tabs.restore(&ids);
        if let Some(id) = activate {
            #[cfg(feature = "panels")]
            {
                self.nav_popups.recent_open = false;
            }
            self.select_tab(ids[&id], window, cx);
        }
        self.session_changed(cx);
        cx.notify();
    }

    fn allocate_restore_surfaces(
        &mut self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<(TabId, WaylandObject)>> {
        let mut surfaces = Vec::with_capacity(count);
        for _ in 0..count {
            let id = self.engine.allocate_tab_id();
            let Some(surface) = self.create_tab_surface(id, window, cx) else {
                self.discard_restore_surfaces(surfaces, window, cx);
                return None;
            };
            surfaces.push((id, surface));
        }
        Some(surfaces)
    }

    fn discard_restore_surfaces(
        &mut self,
        surfaces: Vec<(TabId, WaylandObject)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page.update(cx, |page, _| {
            for (id, _) in surfaces {
                page.forget_tab(id, window);
            }
        });
    }

    fn reopen_snapshots(
        &mut self,
        snapshots: Vec<ClosedTab>,
        surfaces: Vec<(TabId, WaylandObject)>,
        ids: &HashMap<TabId, TabId>,
        target: Option<Drop>,
    ) {
        for (index, (tab, (id, surface))) in snapshots.iter().zip(surfaces).enumerate() {
            let mut position = tab.position;
            position.remap_anchors(ids);
            position.panel = self.restore_panel(position.panel, target);
            let drop = target.filter(|_| index == 0);
            self.tree.insert(id, position.panel, Placement::PanelEnd);
            self.tree.restore_position(id, position, drop);
            self.open_restored_page(id, tab, surface);
        }
        for tab in snapshots {
            self.tree
                .set_folded(ids[&tab.position.id], tab.position.folded);
        }
    }

    fn restore_panel(
        &self,
        original: crate::tabs::PanelId,
        target: Option<Drop>,
    ) -> crate::tabs::PanelId {
        if let Some(drop) = target {
            return drop.panel;
        }
        if self.panel_exists(original) {
            return original;
        }
        self.active_panel
    }

    fn open_restored_page(&mut self, id: TabId, tab: &ClosedTab, surface: WaylandObject) {
        let url = (!tab.url.is_empty() && !is_internal_url(&tab.url)).then(|| tab.url.clone());
        self.engine.send(Command::Wake {
            tab: id,
            url,
            muted: false,
            restored: Some(RestoredView {
                window: self.window_controls.id,
                surface,
                #[cfg(feature = "containers")]
                container: tab.container.clone(),
                history: tab.history.clone(),
                session_storage: tab.session_storage.clone(),
            }),
        });
        self.tabs.insert(
            id,
            TabState {
                title: tab.title.clone(),
                custom_title: tab.custom_title.clone(),
                url: tab.url.clone(),
                container: tab.container.clone(),
                favicon: tab.favicon.clone(),
                session_history: tab.history.clone(),
                session_storage: tab.session_storage.clone(),
                background_since: Some(std::time::Instant::now()),
                ..TabState::default()
            },
        );
    }

    #[cfg(feature = "panels")]
    fn restore_recent_row(
        &mut self,
        id: TabId,
        mut options: RestoreOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        options.target = Some(self.recent_row_destination());
        self.restore_closed_tabs(id, options, window, cx);
    }

    #[cfg(feature = "panels")]
    fn recent_row_destination(&self) -> Drop {
        let panel = self.active_panel;
        let tabs = self.tree.panel_tab_ids(panel, false);
        let (parent, before) = match self.new_tab_placement() {
            Placement::PanelStart => (None, tabs.first().copied()),
            Placement::PanelEnd => (None, None),
            Placement::BeforeOpener(id) => (self.tree.parent_tab(id), Some(id)),
            Placement::AfterOpenerBranch(id) => (
                self.tree.parent_tab(id),
                self.next_recent_restore_sibling(id, &tabs),
            ),
            Placement::FirstChildOf(id) => (Some(id), self.tree.branch(id).get(1).copied()),
            Placement::LastChildOf(id) => (Some(id), None),
        };
        Drop {
            panel,
            parent,
            before,
        }
    }

    #[cfg(feature = "panels")]
    fn next_recent_restore_sibling(&self, id: TabId, tabs: &[TabId]) -> Option<TabId> {
        let branch_end = *self.tree.branch(id).last()?;
        let index = tabs.iter().position(|&tab| tab == branch_end)?;
        let next = *tabs.get(index + 1)?;
        (self.tree.parent_tab(next) == self.tree.parent_tab(id)).then_some(next)
    }

    #[cfg(feature = "panels")]
    pub(super) fn render_recently_closed(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("recently-closed")
            .p(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .child(
                div()
                    .p(scaled_px(6.))
                    .font_weight(FontWeight::BOLD)
                    .child("Recently closed"),
            )
            .when(self.closed_tabs.is_empty(), |list| {
                list.child(
                    div()
                        .p(scaled_px(6.))
                        .text_color(style::dim_fg())
                        .child("No closed tabs"),
                )
            })
            .children(
                self.closed_tabs
                    .list()
                    .flat_map(|entry| entry.tabs.iter().map(move |tab| (entry, tab)))
                    .map(|(entry, tab)| self.render_closed_row(entry, tab, cx)),
            )
    }

    #[cfg(feature = "panels")]
    fn render_closed_row(
        &self,
        entry: &CloseEntry,
        tab: &ClosedTab,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = tab.position.id;
        let tooltip = format!("{}\n{}", tab.title, tab.url);
        let title = tab.title.clone();
        let branch = entry.selection(id, RestoreScope::Branch).len() > 1;
        h_flex()
            .id(("closed-tab", id as usize))
            .role(Role::Button)
            .aria_label(format!(
                "Reopen {}",
                super::tab_media::title_or_address(&tab.title, &tab.url)
            ))
            .h(scaled_px(style::TAB_HEIGHT))
            .flex_none()
            .pl(scaled_px(6. + style::INDENT * tab.position.depth as f32))
            .pr(scaled_px(6.))
            .gap(scaled_px(6.))
            .rounded(scaled_px(style::RADIUS))
            .cursor_pointer()
            .hover(|row| row.bg(style::hover_overlay()))
            .child(closed_icon(tab, self.sidebar_appearance.toolbar_bg()))
            .child(div().flex_1().truncate().child(tab.title.clone()))
            .when(branch, |row| row.child(branch_button(id, cx)))
            .child(super::history_panel::render_time(
                entry.closed_at,
                &self.prefs.borrow(),
            ))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .map(|row| self.register_closed_row(row, id, title, cx))
    }

    #[cfg(feature = "panels")]
    fn register_closed_row(
        &self,
        row: Stateful<Div>,
        id: TabId,
        title: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let browser = cx.entity();
        row.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            let options = RestoreOptions::from_click(event.modifiers());
            this.restore_recent_row(id, options, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                this.restore_recent_row(
                    id,
                    RestoreOptions {
                        scope: RestoreScope::Tab,
                        activate: false,
                        target: None,
                    },
                    window,
                    cx,
                );
            }),
        )
        .on_drag(SidebarTransfer::Closed(id), move |_, _, window, cx| {
            browser.update(cx, |this, cx| {
                this.start_sidebar_transfer(window.mouse_position().x, window, cx)
            });
            cx.new(|_| DragPreview {
                title: title.clone(),
            })
        })
    }
}

#[cfg(feature = "panels")]
fn branch_button(id: TabId, cx: &mut Context<Browser>) -> Stateful<Div> {
    div()
        .id("restore-branch")
        .role(Role::Button)
        .aria_label("Reopen branch")
        .flex_none()
        .px(scaled_px(3.))
        .text_color(style::dim_fg())
        .hover(|row| row.bg(style::pressed_overlay()))
        .child("Branch")
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.restore_recent_row(
                id,
                RestoreOptions {
                    scope: RestoreScope::Branch,
                    activate: false,
                    target: None,
                },
                window,
                cx,
            );
        }))
}

#[cfg(feature = "panels")]
fn closed_icon(tab: &ClosedTab, background: Rgba) -> AnyElement {
    let size = scaled_px(style::FAVICON);
    match &tab.favicon {
        Some(image) => {
            site_icon(SiteIcon::Image(image.clone()), size, background).into_any_element()
        }
        None => svg()
            .data(icon::WEB)
            .size(size)
            .flex_none()
            .text_color(style::dim_fg())
            .into_any_element(),
    }
}

#[cfg(all(test, feature = "panels"))]
mod tests {
    use super::{Modifiers, RestoreOptions, RestoreScope};

    #[test]
    fn row_click_modifiers_select_restore_scope_and_activation() {
        let plain = RestoreOptions::from_click(Modifiers::default());
        assert!(matches!(plain.scope, RestoreScope::Tab));
        assert!(plain.activate);

        let control = RestoreOptions::from_click(Modifiers {
            control: true,
            ..Modifiers::default()
        });
        assert!(matches!(control.scope, RestoreScope::Tab));
        assert!(!control.activate);

        let shift = RestoreOptions::from_click(Modifiers {
            shift: true,
            ..Modifiers::default()
        });
        assert!(matches!(shift.scope, RestoreScope::Branch));
        assert!(!shift.activate);

        let combined = RestoreOptions::from_click(Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        });
        assert!(matches!(combined.scope, RestoreScope::Branch));
        assert!(!combined.activate);
    }
}
