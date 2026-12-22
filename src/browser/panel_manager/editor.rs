use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::shortcuts::{format_shortcut, parse_shortcuts};
use super::{Browser, EditTarget, PanelPopup};
use crate::browser::appearance::SidebarAppearance;
use crate::browser::controls::{sidebar_palette, well};
use crate::browser::sidebar::icon_svg;
use crate::browser::style::{self, container_color, scaled_px};
use crate::colors::ContainerColor;
use crate::containers::Containers;
use crate::panel_layout::{CustomPanelIcon, MoveRule, Panel, PanelIcon};
use crate::tabs::PanelId;

const COLORS: &[ContainerColor] = &[
    ContainerColor::Toolbar,
    ContainerColor::Blue,
    ContainerColor::Turquoise,
    ContainerColor::Green,
    ContainerColor::Yellow,
    ContainerColor::Orange,
    ContainerColor::Red,
    ContainerColor::Pink,
    ContainerColor::Purple,
];

pub(in crate::browser) struct Editor {
    target: EditTarget,
    draft: Panel,
    name: Entity<InputState>,
    shortcuts: Entity<InputState>,
    rules: Entity<InputState>,
    custom_icon: Entity<InputState>,
    routing_open: bool,
    error: Option<String>,
    _enter: Subscription,
}

impl Browser {
    pub(super) fn open_panel_editor(
        &mut self,
        target: EditTarget,
        draft: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = Editor::new(target, draft, window, cx);
        editor.focus(window, cx);
        self.hidden_panels_open = false;
        self.panel_popup = Some(PanelPopup::Edit(editor));
        cx.notify();
    }

    pub(super) fn save_panel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((place, PanelPopup::Edit(mut editor))) = self.take_panel_form(window) else {
            return;
        };
        let result = editor
            .panel_from_inputs(&self.containers, cx)
            .and_then(|panel| self.persist_panel_edit(editor.target.clone(), panel, window, cx));
        if let Err(error) = result {
            editor.error = Some(error);
            self.restore_panel_form(place, PanelPopup::Edit(editor));
        } else if matches!(editor.target, EditTarget::Existing) {
            self.finish_panel_form(place, window, cx);
        }
        cx.notify();
    }

    fn update_panel_draft(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Panel),
    ) {
        if let Some(PanelPopup::Edit(editor)) = self.panel_form_mut(window) {
            update(&mut editor.draft);
            cx.notify();
        }
    }

    #[cfg(feature = "containers")]
    fn cycle_panel_container(&mut self, window: &Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self
            .ordered_containers()
            .into_iter()
            .map(|item| item.id.clone())
            .collect();
        self.update_panel_draft(window, cx, |panel| {
            panel.default_container =
                super::site_editor::next_item(&ids, panel.default_container.as_ref()).cloned()
        });
    }

    pub(in crate::browser) fn render_panel_popup(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.panel_popup.as_ref()?;
        let content = match popup {
            PanelPopup::Edit(editor) => self.render_panel_editor(editor, cx).into_any_element(),
            PanelPopup::Auxiliary(editor) => {
                self.render_auxiliary_editor(editor, cx).into_any_element()
            }
            PanelPopup::Site(editor) => self.render_site_editor(editor, cx).into_any_element(),
            #[cfg(feature = "containers")]
            PanelPopup::Identities(popup) => self.render_identity_popup(popup, cx),
            PanelPopup::Remove { panel, error } => self
                .render_panel_removal(*panel, error.as_deref(), cx)
                .into_any_element(),
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(
                    div()
                        .absolute()
                        .top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
                        .bottom(scaled_px(style::MARGIN))
                        .left(scaled_px(style::MARGIN))
                        .right(scaled_px(style::MARGIN))
                        .child(panel_popup_frame(content, &self.sidebar_appearance, cx)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_panel_editor(
        &self,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let creating = !matches!(editor.target, EditTarget::Existing);
        v_flex()
            .gap_1()
            .child(heading(if creating {
                "New panel"
            } else {
                "Panel settings"
            }))
            .child(well(Input::new(&editor.name).small(), &editor.name, cx))
            .child(field_label("Icon"))
            .child(render_icon_picker(
                &editor.draft,
                &self.sidebar_appearance,
                cx,
            ))
            .child(field_label("Color"))
            .child(render_color_picker(
                editor.draft.color,
                &self.sidebar_appearance,
                cx,
            ))
            .children({
                #[cfg(feature = "containers")]
                {
                    Some(
                        v_flex()
                            .child(field_label("Default container"))
                            .child(self.render_default_container(&editor.draft, cx)),
                    )
                }
                #[cfg(not(feature = "containers"))]
                {
                    None::<Div>
                }
            })
            .child(render_panel_flags(&editor.draft, cx))
            .child(field_label("New-tab shortcuts"))
            .child(well(
                Input::new(&editor.shortcuts).small(),
                &editor.shortcuts,
                cx,
            ))
            .child(field_label(
                "Separate entries with spaces. Use | for a new row, or enter a JSON list.",
            ))
            .children(editor.error.as_deref().map(error_text))
            .child(self.routing_toggle(cx))
            .children(
                editor
                    .routing_open
                    .then(|| self.render_routing_editor(editor, cx)),
            )
            .child(editor_footer(creating, cx))
    }

    fn routing_toggle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        popup_button("panel-routing", "Routing and drop rules").on_click(cx.listener(
            |this, _, window, cx| {
                if let Some(PanelPopup::Edit(editor)) = this.panel_form_mut(window) {
                    editor.routing_open = !editor.routing_open;
                    cx.notify();
                }
            },
        ))
    }

    #[cfg(feature = "containers")]
    fn render_default_container(&self, draft: &Panel, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = draft
            .default_container
            .as_deref()
            .and_then(|id| self.containers.find(id))
            .map_or("No container", |item| item.name.as_str());
        popup_button("panel-container", name.to_owned())
            .aria_label(format!("Default container: {name}"))
            .on_click(cx.listener(|this, _, window, cx| this.cycle_panel_container(window, cx)))
    }

    #[cfg(feature = "containers")]
    fn drop_container_label(&self, draft: &Panel) -> &str {
        match draft.drop_container.as_deref() {
            None => "Keep the original container",
            Some("") => "No container",
            Some(id) => self
                .containers
                .find(id)
                .map_or("Unknown container", |entry| entry.name.as_str()),
        }
    }

    fn render_routing_editor(&self, editor: &Editor, cx: &mut Context<Self>) -> Div {
        #[cfg(feature = "containers")]
        let drop = self.drop_container_label(&editor.draft);
        let prefs = self.prefs.borrow();
        let excluded = editor
            .draft
            .move_excluded_to
            .and_then(|id| prefs.panel_layout().find(id));
        let excluded = excluded.map_or("Stay in panel", |panel| panel.name.as_str());
        let form = v_flex().gap_1();
        #[cfg(feature = "containers")]
        let form = form.child(field_label("Container for dropped tabs")).child(
            popup_button("drop-container", drop.to_owned())
                .aria_label(format!("Container for dropped tabs: {drop}"))
                .on_click(cx.listener(|this, _, window, cx| this.cycle_drop_container(window, cx))),
        );
        form.child(field_label("Move rules (space-separated)"))
            .child(well(Input::new(&editor.rules).small(), &editor.rules, cx))
            .child(field_label(
                #[cfg(feature = "containers")]
                "URL, /regexp/, or container:id. Prefix top: for roots and off: to disable a rule.",
                #[cfg(not(feature = "containers"))]
                "URL or /regexp/. Prefix top: for roots and off: to disable a rule.",
            ))
            .child(field_label("Custom icon (optional)"))
            .child(well(
                Input::new(&editor.custom_icon).small(),
                &editor.custom_icon,
                cx,
            ))
            .child(field_label("If no rule matches"))
            .child(
                popup_button("excluded-panel", excluded.to_owned())
                    .aria_label(format!("If no rule matches: {excluded}"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.cycle_excluded_panel(window, cx)),
                    ),
            )
    }

    #[cfg(feature = "containers")]
    fn cycle_drop_container(&mut self, window: &Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = std::iter::once(String::new())
            .chain(
                self.ordered_containers()
                    .into_iter()
                    .map(|item| item.id.clone()),
            )
            .collect();
        self.update_panel_draft(window, cx, |panel| {
            panel.drop_container =
                super::site_editor::next_item(&ids, panel.drop_container.as_ref()).cloned()
        });
    }

    fn cycle_excluded_panel(&mut self, window: &Window, cx: &mut Context<Self>) {
        let ids = self.panel_ids();
        self.update_panel_draft(window, cx, |panel| {
            let choices: Vec<_> = ids.into_iter().filter(|&id| id != panel.id).collect();
            panel.move_excluded_to =
                super::site_editor::next_item(&choices, panel.move_excluded_to.as_ref()).copied();
        });
    }

    fn render_panel_removal(
        &self,
        panel: PanelId,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ids = self.tree.panel_tab_ids(panel, true);
        v_flex()
            .gap_1()
            .child(heading("Remove panel"))
            .child(format!("{}: {} tab(s)", self.panel(panel).name, ids.len()))
            .children(error.map(error_text))
            .children(
                self.panel_ids()
                    .into_iter()
                    .filter(|&to| to != panel && !ids.is_empty())
                    .map(|to| {
                        self.removal_button(
                            panel,
                            Some(to),
                            format!("Move to {}", self.panel(to).name),
                            cx,
                        )
                    }),
            )
            .child(
                self.removal_button(
                    panel,
                    None,
                    if ids.is_empty() {
                        "Remove empty panel"
                    } else {
                        "Close its tabs"
                    }
                    .into(),
                    cx,
                ),
            )
            .child(cancel_button(cx))
    }

    fn removal_button(
        &self,
        panel: PanelId,
        to: Option<PanelId>,
        label: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        popup_button(("remove-panel", to.unwrap_or(panel)), label).on_click(cx.listener(
            move |this, _, window, cx| match this.remove_panel(panel, to, window, cx) {
                Ok(()) => {
                    this.close_panel_popup(window, cx);
                }
                Err(error) => {
                    this.panel_popup = Some(PanelPopup::Remove {
                        panel,
                        error: Some(error),
                    });
                    cx.notify();
                }
            },
        ))
    }
}

impl Editor {
    pub(super) fn new(
        target: EditTarget,
        draft: Panel,
        window: &mut Window,
        cx: &mut Context<Browser>,
    ) -> Self {
        let name = editor_input("Panel name", draft.name.clone(), window, cx);
        let shortcuts = draft
            .new_tab_buttons
            .iter()
            .map(format_shortcut)
            .collect::<Vec<_>>()
            .join(" ");
        let rules = draft
            .move_rules
            .iter()
            .map(format_rule)
            .collect::<Vec<_>>()
            .join(" ");
        let custom_icon = draft
            .custom_icon
            .as_ref()
            .map(CustomPanelIcon::editor_value)
            .unwrap_or_default();
        let enter = cx.subscribe_in(&name, window, |this, _, event, window, cx| {
            let browser_window = window.window_handle().window_id() == this.window_controls.id;
            if browser_window && matches!(event, InputEvent::PressEnter { .. }) {
                this.save_panel_editor(window, cx);
            }
        });
        Self {
            target,
            draft,
            name,
            shortcuts: editor_input(
                #[cfg(feature = "containers")]
                "URL or container:id",
                #[cfg(not(feature = "containers"))]
                "URL",
                shortcuts,
                window,
                cx,
            ),
            rules: editor_input(
                #[cfg(feature = "containers")]
                "URL pattern or container:id",
                #[cfg(not(feature = "containers"))]
                "URL pattern",
                rules,
                window,
                cx,
            ),
            custom_icon: editor_input("text:ABC or file:/path/to/icon", custom_icon, window, cx),
            routing_open: false,
            error: None,
            _enter: enter,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Browser>) {
        self.name.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub(super) fn name_is_focused(&self, window: &Window, cx: &App) -> bool {
        self.name.read(cx).focus_handle(cx).is_focused(window)
    }

    fn panel_from_inputs(&self, containers: &Containers, cx: &App) -> Result<Panel, String> {
        let name = self.name.read(cx).value();
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a panel name.".into());
        }
        let text = self.shortcuts.read(cx).value();
        let new_tab_buttons = parse_shortcuts(&text, containers)?;
        let custom_icon = CustomPanelIcon::parse(&self.custom_icon.read(cx).value())?;
        let move_rules = self
            .rules
            .read(cx)
            .value()
            .split_whitespace()
            .map(parse_rule)
            .collect();
        Ok(Panel {
            name: name.into(),
            new_tab_buttons,
            custom_icon,
            move_rules,
            ..self.draft.clone()
        })
    }
}

fn editor_input(
    placeholder: &str,
    value: String,
    window: &mut Window,
    cx: &mut Context<Browser>,
) -> Entity<InputState> {
    let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_owned()));
    state.update(cx, |input, cx| input.set_value(value, window, cx));
    state
}

fn parse_rule(text: &str) -> MoveRule {
    let disabled = text.strip_prefix("off:");
    let text = disabled.unwrap_or(text);
    let top_only = text.strip_prefix("top:");
    let text = top_only.unwrap_or(text);
    let (container, url) = if let Some(tail) = text.strip_prefix("container:") {
        let (id, url) = tail.split_once('@').unwrap_or((tail, ""));
        (Some(id.to_owned()), url)
    } else {
        (None, text)
    };
    MoveRule {
        url: url.into(),
        container,
        top_level_only: top_only.is_some(),
        disabled: disabled.is_some(),
    }
}

fn format_rule(rule: &MoveRule) -> String {
    let off = if rule.disabled { "off:" } else { "" };
    let top = if rule.top_level_only { "top:" } else { "" };
    match rule.container.as_deref() {
        Some(id) if rule.url.is_empty() => format!("{off}{top}container:{id}"),
        Some(id) => format!("{off}{top}container:{id}@{}", rule.url),
        None => format!("{off}{top}{}", rule.url),
    }
}

fn render_icon_picker(
    panel: &Panel,
    appearance: &SidebarAppearance,
    cx: &mut Context<Browser>,
) -> Div {
    h_flex()
        .flex_wrap()
        .gap_1()
        .children(
            PanelIcon::ALL
                .iter()
                .copied()
                .enumerate()
                .map(|(index, icon)| {
                    choice(("panel-icon", index), panel.icon == icon, icon.label())
                        .child(icon_svg(
                            icon.asset(),
                            15.,
                            appearance.marker_color(panel.color),
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_panel_draft(window, cx, |panel| panel.icon = icon)
                        }))
                }),
        )
}

fn render_color_picker(
    current: ContainerColor,
    appearance: &SidebarAppearance,
    cx: &mut Context<Browser>,
) -> Div {
    h_flex()
        .flex_wrap()
        .gap_1()
        .children(COLORS.iter().copied().enumerate().map(|(index, color)| {
            choice(
                ("panel-color", index),
                current == color,
                format!("{color:?}"),
            )
            .child(
                div()
                    .size(scaled_px(11.))
                    .rounded_full()
                    .bg(appearance.marker_color(color)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.update_panel_draft(window, cx, |panel| panel.color = color)
            }))
        }))
}

fn choice(
    id: impl Into<ElementId>,
    selected: bool,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_toggled(selected.into())
        .size(scaled_px(style::PANEL_CHOICE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .when(selected, |this| {
            this.bg(style::nav_active_bg())
                .border_1()
                .border_color(style::accent())
        })
        .hover(|this| this.bg(style::hover_overlay()))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

#[derive(Clone, Copy)]
enum PanelFlag {
    Locked,
    SkipOnSwitching,
    NoEmpty,
}

impl PanelFlag {
    fn field(self, panel: &mut Panel) -> &mut bool {
        match self {
            Self::Locked => &mut panel.locked_panel,
            Self::SkipOnSwitching => &mut panel.skip_on_switching,
            Self::NoEmpty => &mut panel.no_empty,
        }
    }
}

fn render_panel_flags(panel: &Panel, cx: &mut Context<Browser>) -> Div {
    let flags = [
        (PanelFlag::Locked, "Lock panel", panel.locked_panel),
        (
            PanelFlag::SkipOnSwitching,
            "Skip when cycling",
            panel.skip_on_switching,
        ),
        (PanelFlag::NoEmpty, "Keep a tab open", panel.no_empty),
    ];
    v_flex().children(
        flags
            .into_iter()
            .enumerate()
            .map(|(index, (flag, label, checked))| {
                let mark = if checked { "[x]" } else { "[ ]" };
                popup_button(("panel-flag", index), format!("{mark} {label}"))
                    .role(Role::CheckBox)
                    .aria_label(label)
                    .aria_toggled(checked.into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_panel_draft(window, cx, |panel| {
                            let value = flag.field(panel);
                            *value = !*value;
                        });
                    }))
            }),
    )
}

fn editor_footer(creating: bool, cx: &mut Context<Browser>) -> Div {
    h_flex()
        .justify_end()
        .gap_1()
        .child(cancel_form_button(cx))
        .child(
            popup_button("save-panel", if creating { "Create" } else { "Save" })
                .border_1()
                .border_color(style::accent())
                .on_click(cx.listener(|this, _, window, cx| this.save_panel_editor(window, cx))),
        )
}

pub(super) fn cancel_form_button(cx: &mut Context<Browser>) -> Stateful<Div> {
    popup_button("cancel-panel-form", "Cancel")
        .on_click(cx.listener(|this, _, window, cx| this.cancel_panel_form(window, cx)))
}

pub(super) fn cancel_button(cx: &mut Context<Browser>) -> Stateful<Div> {
    popup_button("cancel-panel-popup", "Cancel").on_click(cx.listener(|this, _, window, cx| {
        this.close_panel_popup(window, cx);
    }))
}

fn panel_popup_frame(
    content: AnyElement,
    appearance: &SidebarAppearance,
    cx: &App,
) -> Stateful<Div> {
    v_flex()
        .id("panel-popup")
        .max_h_full()
        .overflow_y_scroll()
        .p_2()
        .rounded(scaled_px(style::RADIUS))
        .plate(&sidebar_palette(appearance, appearance.toolbar_bg(), cx))
        .child(div().flex_none().child(content))
}

pub(super) fn popup_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    popup_row(id, label.clone()).child(label)
}

/// The face of `popup_button` for a caller that draws its own content; `label` only names it.
pub(super) fn popup_row(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .px_2()
        .py_1()
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .hover(|style| style.bg(style::hover_overlay()))
}

pub(super) fn heading(label: &'static str) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(label)
}

pub(super) fn field_label(label: &'static str) -> Div {
    div().text_size(scaled_px(12.)).child(label)
}

pub(super) fn error_text(error: &str) -> Div {
    div()
        .text_color(container_color(ContainerColor::Red))
        .child(error.to_owned())
}

#[cfg(test)]
mod rule_parser_fuzz;

#[cfg(test)]
mod tests {
    use super::{
        Containers, Panel, PanelFlag, format_rule, format_shortcut, parse_rule, parse_shortcuts,
    };

    #[test]
    fn each_panel_flag_toggles_only_its_own_setting() {
        let flags = |panel: &Panel| (panel.locked_panel, panel.skip_on_switching, panel.no_empty);
        for (flag, expected) in [
            (PanelFlag::Locked, (true, false, false)),
            (PanelFlag::SkipOnSwitching, (false, true, false)),
            (PanelFlag::NoEmpty, (false, false, true)),
        ] {
            let mut panel = Panel::default();
            *flag.field(&mut panel) = true;
            assert_eq!(flags(&panel), expected);
        }
    }

    #[test]
    fn move_rule_without_a_url_keeps_its_short_container_form() {
        for text in [
            "off:top:container:work",
            "container:work@https://example.com/",
        ] {
            assert_eq!(format_rule(&parse_rule(text)), text);
        }
    }

    #[test]
    fn move_rule_prefixes_set_the_disabled_and_top_level_flags() {
        let rule = parse_rule("off:top:container:work@https://example.com/");
        assert!(rule.disabled && rule.top_level_only);
        assert_eq!(rule.container.as_deref(), Some("work"));
        assert_eq!(rule.url, "https://example.com/");
        let rule = parse_rule("example.com");
        assert!(!rule.disabled && !rule.top_level_only);
        assert_eq!((rule.container, rule.url.as_str()), (None, "example.com"));
    }

    #[test]
    fn panel_shortcut_parses_a_plain_url_and_rejects_an_unknown_container() {
        let containers = Containers::default();
        let url = "https://example.com/?a=1@2";
        let shortcuts = parse_shortcuts(url, &containers).unwrap();
        assert_eq!(shortcuts.len(), 1);
        assert_eq!(shortcuts[0].url.as_deref(), Some(url));
        assert_eq!(format_shortcut(&shortcuts[0]), url);
        assert!(parse_shortcuts("container:unknown@https://example.com/", &containers).is_err());
        assert!(parse_shortcuts("example.com", &containers).is_err());
    }
}
