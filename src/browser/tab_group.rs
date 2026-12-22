use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::appearance::variables::StyleVariables;
use super::{Browser, GROUP_URL, style};
use crate::browser::controls::well;
use crate::engine::TabId;
use crate::prefs::PrefValue;
use crate::tabs::{PanelId, Placement};

mod title;
pub(super) use title::group_title;

const SHOW_CONFIG: &str = "tabs.show_new_group_config";
const GROUP_TILE_WIDTH: f32 = 140.;
const GROUP_PROMPT_BACKDROP: u32 = 0x00000060;

pub(super) struct GroupDraft {
    ids: Vec<TabId>,
    activate: bool,
    title: Entity<InputState>,
    skip_next: bool,
    _subscription: Subscription,
}

impl Browser {
    pub(super) fn group_tabs(
        &mut self,
        ids: &[TabId],
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = ids.first() else { return };
        let prefs = self.prefs.borrow();
        if self.tree.is_pinned(*first) || !prefs.bool("tabs.tree") {
            return;
        }
        let ask = prefs.bool(SHOW_CONFIG);
        drop(prefs);
        let title = self.suggest_group_title(ids);
        if ask {
            self.show_group_config(ids, activate, title, window, cx);
        } else {
            self.create_tab_group(ids, activate, Some(title), window, cx);
        }
    }

    fn suggest_group_title(&self, ids: &[TabId]) -> SharedString {
        let pages: Vec<_> = self
            .tree
            .branch_roots(ids)
            .into_iter()
            .flat_map(|id| self.tree.branch(id))
            .filter_map(|id| self.tabs.get(&id))
            .map(|tab| (tab.title.as_ref(), tab.url.as_str()))
            .collect();
        group_title(&pages).into()
    }

    fn show_group_config(
        &mut self,
        ids: &[TabId],
        activate: bool,
        suggested_title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Tab group"));
        let subscription =
            cx.subscribe_in(&title, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.confirm_group_config(window, cx);
                }
            });
        self.group_draft = Some(GroupDraft {
            ids: ids.to_vec(),
            activate,
            title: title.clone(),
            skip_next: false,
            _subscription: subscription,
        });
        title.update(cx, |input, cx| {
            input.set_value(suggested_title, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    fn confirm_group_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.group_draft.take() else {
            return;
        };
        let value = draft.title.read(cx).value();
        let name = value.trim();
        let title = (!name.is_empty()).then(|| SharedString::from(name.to_owned()));
        if draft.skip_next {
            self.save_group_prompt_preference();
        }
        let ids: Vec<_> = draft
            .ids
            .into_iter()
            .filter(|id| self.tabs.contains_key(id) && !self.tree.is_pinned(*id))
            .collect();
        self.focus_content(window, cx);
        self.create_tab_group(&ids, draft.activate, title, window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn save_group_prompt_preference(&mut self) {
        if let Err(error) = self
            .prefs
            .borrow_mut()
            .set(SHOW_CONFIG, PrefValue::Bool(false))
        {
            self.engine_error = Some(format!("save group prompt preference: {error}"));
        }
    }

    pub(super) fn cancel_group_config(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.group_draft.take().is_none() {
            return false;
        }
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    pub(super) fn render_group_config(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let draft = self.group_draft.as_ref()?;
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(GROUP_PROMPT_BACKDROP))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.cancel_group_config(window, cx);
                cx.stop_propagation();
            }));
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(backdrop)
                .child(self.group_config_card(draft, cx)),
        ))
    }

    fn group_config_card(&self, draft: &GroupDraft, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("group-configuration")
            .occlude()
            .w(px(320.))
            .p_4()
            .gap_3()
            .rounded(px(style::RADIUS))
            .plate(&Palette::of(cx))
            .text_color(style::frame_fg())
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(div().text_lg().child("New tab group"))
            .child(well(Input::new(&draft.title), &draft.title, cx))
            .child(self.group_prompt_toggle(draft.skip_next, cx))
            .child(self.group_config_buttons(cx))
    }

    fn group_config_buttons(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .justify_end()
            .gap_2()
            .child(
                Button::new("cancel-group")
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cancel_group_config(window, cx);
                    })),
            )
            .child(
                Button::new("create-group")
                    .primary()
                    .label("Create")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.confirm_group_config(window, cx)),
                    ),
            )
    }

    fn group_prompt_toggle(&self, enabled: bool, cx: &mut Context<Self>) -> Button {
        let label = if enabled {
            "✓ Don't ask again"
        } else {
            "Don't ask again"
        };
        Button::new("skip-group-prompt")
            .ghost()
            .label(label)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(draft) = &mut this.group_draft {
                    draft.skip_next = !draft.skip_next;
                    cx.notify();
                }
            }))
    }

    pub(super) fn render_group_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.borrow();
        let grid = prefs.str("tabs.group_layout") == "grid";
        let vars = StyleVariables::read(prefs.str("sidebar.group_style_variables"));
        drop(prefs);
        let children = self
            .tree
            .children(self.active)
            .filter_map(|id| self.render_group_child(id, grid, &vars, cx));
        let children = if grid {
            h_flex().flex_wrap().gap_2().children(children)
        } else {
            v_flex().gap_1().children(children)
        };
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
            .child(children)
    }

    fn render_group_child(
        &self,
        id: TabId,
        grid: bool,
        vars: &StyleVariables,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(&id)?;
        let hover_bg = vars.active_bg.unwrap_or_else(style::hover_overlay);
        let hover_fg = vars.active_fg;
        Some(
            div()
                .id(("group-child", id as usize))
                .role(Role::Link)
                .aria_label(tab.display_title().clone())
                .px_3()
                .py_2()
                .rounded(px(style::RADIUS))
                .when(grid, |tile| {
                    tile.w(px(GROUP_TILE_WIDTH))
                        .truncate()
                        .bg(vars.toolbar_bg.unwrap_or_else(style::toolbar_bg))
                })
                .child(tab.display_title().clone())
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

    pub(super) fn group_pinned_opener(
        &mut self,
        opener: TabId,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Placement {
        let prefs = self.prefs.borrow();
        let enabled = prefs.bool("tabs.pinned_auto_group") && prefs.bool("tabs.tree");
        drop(prefs);
        if !enabled || !self.tree.is_pinned(opener) {
            return placement;
        }
        let key = (opener, panel);
        if let Some(group) = self
            .pinned_groups
            .get(&key)
            .copied()
            .filter(|&group| self.tree.panel(group) == Some(panel) && self.is_tab_group(group))
        {
            return Placement::LastChildOf(group);
        }
        let Some(group) = self.create_pinned_opener_group(opener, panel, placement, window, cx)
        else {
            return placement;
        };
        self.pinned_groups.insert(key, group);
        Placement::LastChildOf(group)
    }

    fn create_pinned_opener_group(
        &mut self,
        opener: TabId,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let tab = self.tabs.get(&opener)?;
        let container = tab.container.clone();
        let name = tab.display_title().clone();
        let group = self.create_web_tab_in(panel, placement, container, window, cx)?;
        self.load_tab_url(group, GROUP_URL, window, cx);
        self.update_tab(group, |tab| tab.custom_title = Some(name));
        Some(group)
    }

    pub(super) fn is_tab_group(&self, id: TabId) -> bool {
        self.tabs.get(&id).is_some_and(|tab| tab.url == GROUP_URL)
    }
}
