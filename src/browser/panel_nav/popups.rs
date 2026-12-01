use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Browser, SidebarView};
use crate::browser::style::{self, scaled_px};
use crate::engine::TabId;

#[derive(Default)]
pub(in crate::browser) struct NavPopups {
    search: Option<NavSearch>,
    pub(super) recent_open: bool,
}

struct NavSearch {
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl NavPopups {
    pub(super) fn search_open(&self) -> bool {
        self.search.is_some()
    }
}

impl Browser {
    pub(super) fn toggle_nav_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.nav_popups.search.take().is_some() {
            self.focus_content(window, cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search tabs"));
        let subscription = cx.subscribe(
            &input,
            |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify(),
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.sidebar_view = SidebarView::Tabs;
        self.nav_popups.search = Some(NavSearch {
            input,
            _subscription: subscription,
        });
    }

    pub(in crate::browser) fn close_nav_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let closed_search = self.nav_popups.search.take().is_some();
        let closed_recent = std::mem::take(&mut self.nav_popups.recent_open);
        if closed_search || closed_recent {
            self.focus_content(window, cx);
            cx.notify();
        }
        closed_search || closed_recent
    }

    pub(super) fn nav_search_query(&self, cx: &App) -> String {
        self.nav_popups
            .search
            .as_ref()
            .map_or_else(String::new, |search| {
                search.input.read(cx).value().trim().to_lowercase()
            })
    }

    pub(super) fn nav_search_matches(&self, id: TabId, query: &str) -> bool {
        let Some(tab) = self.tabs.get(&id) else {
            return false;
        };
        tab.display_title().to_lowercase().contains(query) || tab.url.to_lowercase().contains(query)
    }

    pub(in crate::browser) fn render_nav_search(&self) -> Option<Div> {
        let search = self.nav_popups.search.as_ref()?;
        Some(div().px_1().pb_1().child(Input::new(&search.input).small()))
    }

    pub(in crate::browser) fn render_nav_search_results(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let query = self.nav_search_query(cx);
        if query.is_empty() {
            return None;
        }
        let matches: Vec<_> = self
            .tree
            .pinned()
            .into_iter()
            .chain(self.tree.panel_tab_ids(self.active_panel, false))
            .filter(|&id| self.nav_search_matches(id, &query))
            .collect();
        Some(
            v_flex()
                .id("nav-search-results")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_1()
                .when(matches.is_empty(), |list| list.child("No matching tabs"))
                .children(matches.into_iter().map(|id| {
                    let title = self.tabs[&id].display_title().clone();
                    result_button(("nav-search-tab", id as usize), title).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.nav_popups.search = None;
                            this.select_tab(id, window, cx);
                            this.focus_content(window, cx);
                        },
                    ))
                }))
                .into_any_element(),
        )
    }

    pub(in crate::browser) fn render_recent_nav_popup(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.nav_popups.recent_open {
            return None;
        }
        let entries: Vec<_> = self.closed_tabs.entries().collect();
        Some(
            v_flex()
                .id("nav-recently-closed")
                .absolute()
                .top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
                .left(scaled_px(style::MARGIN))
                .right(scaled_px(style::MARGIN))
                .max_h(scaled_px(style::NAV_PICKER_MAX_HEIGHT))
                .overflow_y_scroll()
                .p_2()
                .rounded(scaled_px(style::RADIUS))
                .shadow_lg()
                .bg(style::toolbar_bg())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.nav_popups.recent_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Recently closed"),
                )
                .when(entries.is_empty(), |list| list.child("No closed tabs"))
                .children(entries.into_iter().rev().map(|(index, closed)| {
                    let label = if closed.url.is_empty() {
                        "New Tab"
                    } else {
                        &closed.url
                    };
                    result_button(("nav-closed-tab", index), label.to_owned()).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.nav_popups.recent_open = false;
                            this.restore_closed_at(index, window, cx);
                            cx.notify();
                        }),
                    )
                }))
                .into_any_element(),
        )
    }
}

fn result_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .truncate()
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .hover(|button| button.bg(style::hover_overlay()))
        .child(label.into())
}
