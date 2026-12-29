//! Current-site editor: panel move rules, plus the container reopen rule
//! when the `containers` feature is enabled.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::editor::{cancel_button, error_text, field_label, heading, popup_button};
use super::{Browser, PanelPopup};
use crate::browser::controls::well;
use crate::browser::style::{self, scaled_px};
use crate::colors::ContainerColor;
#[cfg(feature = "containers")]
use crate::containers::{ContainerId, Containers};
use crate::engine::TabId;
use crate::panel_layout::MoveRule;
use crate::tabs::PanelId;

pub(in crate::browser) struct SiteEditor {
    tab: TabId,
    host: String,
    url_pattern: Entity<InputState>,
    saved_pattern: Option<String>,
    #[cfg(feature = "containers")]
    container: Option<ContainerId>,
    #[cfg(feature = "containers")]
    saved_container: Option<ContainerId>,
    panel: Option<PanelId>,
    top_level_only: bool,
    /// The panel and `top_level_only` before the user edits.
    saved_place: (Option<PanelId>, bool),
    error: Option<String>,
}

pub(super) fn input(
    value: &str,
    window: &mut Window,
    cx: &mut Context<Browser>,
) -> Entity<InputState> {
    let state = cx.new(|cx| InputState::new(window, cx));
    state.update(cx, |input, cx| {
        input.set_value(value.to_owned(), window, cx)
    });
    state
}

impl Browser {
    pub(in crate::browser) fn open_site_editor(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(uri) = self
            .tabs
            .get(&tab)
            .and_then(|tab| url::Url::parse(&tab.url).ok())
        else {
            return;
        };
        let Some(host) = uri
            .host_str()
            .filter(|_| matches!(uri.scheme(), "http" | "https"))
        else {
            return;
        };
        let host = host.trim_end_matches('.').to_owned();
        #[cfg(feature = "containers")]
        let container = self
            .containers
            .rules()
            .find(|(_, site)| *site == host)
            .map(|(id, _)| id.clone());
        let placement = self.known_site_placement(uri.as_str(), &host);
        let (panel, top_level_only, saved_pattern) = match placement {
            Some((id, rule)) => (Some(id), rule.top_level_only, Some(rule.url)),
            None => (None, false, None),
        };
        let pattern = saved_pattern
            .as_deref()
            .filter(|pattern| !is_host_rule(pattern, &host));
        let url_pattern = input(pattern.unwrap_or_default(), window, cx);
        self.panel_popup = Some(PanelPopup::Site(SiteEditor {
            tab,
            host,
            url_pattern,
            saved_pattern,
            #[cfg(feature = "containers")]
            saved_container: container.clone(),
            #[cfg(feature = "containers")]
            container,
            panel,
            top_level_only,
            saved_place: (panel, top_level_only),
            error: None,
        }));
        self.focus_content(window, cx);
        cx.notify();
    }
    fn known_site_placement(&self, url: &str, host: &str) -> Option<(PanelId, MoveRule)> {
        let prefs = self.prefs.borrow();
        prefs.panel_layout().panels().iter().find_map(|panel| {
            let rule = panel.move_rules.iter().find(|rule| {
                let url_only = rule.container.is_none() && !rule.disabled;
                url_only && (is_host_rule(&rule.url, host) || rule.matches(url, None, true))
            })?;
            Some((panel.id, rule.clone()))
        })
    }
    fn save_site_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(PanelPopup::Site(mut editor)) = self.panel_popup.take() else {
            return;
        };
        match self.save_site_rules(&editor, cx) {
            Ok(()) => self.apply_saved_site_rules(&editor, window, cx),
            Err(error) => {
                editor.error = Some(error);
                self.panel_popup = Some(PanelPopup::Site(editor));
            }
        }
        self.focus_content(window, cx);
        cx.notify();
    }
    fn save_site_rules(
        &mut self,
        editor: &SiteEditor,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        #[cfg(feature = "containers")]
        let containers = self.containers_with_site(editor)?;
        self.save_site_panel_rule(editor, cx)?;
        #[cfg(feature = "containers")]
        if let Some(containers) = containers {
            self.persist_containers(containers, cx)?;
        }
        Ok(())
    }
    #[cfg(feature = "containers")]
    fn containers_with_site(&self, editor: &SiteEditor) -> Result<Option<Containers>, String> {
        if editor.container == editor.saved_container {
            return Ok(None);
        }
        let mut config = (*self.containers).clone();
        config.set_site(&editor.host, editor.container.as_deref())?;
        Ok(Some(config))
    }
    fn apply_saved_site_rules(
        &mut self,
        editor: &SiteEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.route_tab_to_panel(editor.tab, window, cx);
        #[cfg(feature = "containers")]
        if editor.container != editor.saved_container
            && let Some(container) = editor.container.clone()
        {
            self.reopen_menu_tabs(&[editor.tab], Some(container), window, cx);
        }
    }
    fn save_site_panel_rule(&self, editor: &SiteEditor, cx: &App) -> Result<(), String> {
        let mut layout = self.panel_layout();
        let draft = editor.url_pattern.read(cx).value();
        let pattern = draft.trim();
        let pattern = if pattern.is_empty() {
            host_rule(&editor.host)
        } else {
            pattern.into()
        };
        let is_same_rule = match &editor.saved_pattern {
            Some(saved) if is_host_rule(saved, &editor.host) => draft.trim().is_empty(),
            Some(saved) => *saved == pattern,
            None => editor.panel.is_none(),
        };
        if is_same_rule && editor.saved_place == (editor.panel, editor.top_level_only) {
            return Ok(());
        }
        for mut panel in layout.panels().to_vec() {
            panel.move_rules.retain(|rule| {
                let edited = editor.saved_pattern.as_deref() == Some(rule.url.as_str());
                let replaced = edited || same_site_rule(&rule.url, &pattern, &editor.host);
                rule.disabled || rule.container.is_some() || !replaced
            });
            if editor.panel == Some(panel.id) {
                panel.move_rules.push(MoveRule {
                    url: pattern.clone(),
                    top_level_only: editor.top_level_only,
                    ..MoveRule::default()
                });
            }
            layout.update(panel);
        }
        self.prefs.borrow_mut().save_panel_layout(layout)
    }
    pub(super) fn render_site_editor(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        let form = v_flex().gap_2().child(
            v_flex()
                .child(heading("Site settings"))
                .child(field_label_owned(editor.host.clone())),
        );
        #[cfg(feature = "containers")]
        let form = form.child(self.render_site_container_choices(editor, cx));
        form.child(self.render_site_panel_choices(editor, cx))
            .children(editor.error.as_deref().map(error_text))
            .child(
                h_flex()
                    .justify_end()
                    .gap_1()
                    .child(cancel_button(cx))
                    .child(
                        popup_button("save-site", "Save")
                            .border_1()
                            .border_color(style::accent_mark(style::is_dark()))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.save_site_editor(window, cx)
                                }),
                            ),
                    ),
            )
    }
    #[cfg(feature = "containers")]
    fn render_site_container_choices(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        let choices = std::iter::once((None, "None".to_owned())).chain(
            self.ordered_containers()
                .into_iter()
                .map(|item| (Some(item.id.clone()), item.name.clone())),
        );
        v_flex()
            .child(heading("Open in container"))
            .children(choices.enumerate().map(|(index, (id, name))| {
                let selected = editor.container == id;
                choice_row(("site-container", index), name, selected).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(PanelPopup::Site(editor)) = &mut this.panel_popup {
                            editor.container = id.clone();
                            cx.notify();
                        }
                    },
                ))
            }))
    }
    fn render_site_panel_choices(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        let prefs = self.prefs.borrow();
        let choices = std::iter::once((None, "None".to_owned())).chain(
            prefs
                .panel_layout()
                .panels()
                .iter()
                .map(|panel| (Some(panel.id), panel.name.clone())),
        );
        let rows = choices.enumerate().map(|(index, (id, name))| {
            choice_row(("site-panel", index), name, editor.panel == id).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(PanelPopup::Site(editor)) = &mut this.panel_popup {
                        editor.panel = id;
                        cx.notify();
                    }
                },
            ))
        });
        v_flex()
            .child(heading("Move tabs to panel"))
            .children(rows)
            .when(editor.panel.is_some(), |list| {
                list.child(
                    check_row("site-roots-only", "Only root tabs", editor.top_level_only)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_site_top_level(cx))),
                )
                .child(field_label("URL pattern (optional)"))
                .child(well(
                    Input::new(&editor.url_pattern).small(),
                    &editor.url_pattern,
                    cx,
                ))
                .child(field_label("Text or /regexp/. Blank matches this site."))
            })
    }
    fn toggle_site_top_level(&mut self, cx: &mut Context<Self>) {
        if let Some(PanelPopup::Site(editor)) = &mut self.panel_popup {
            editor.top_level_only = !editor.top_level_only;
            cx.notify();
        }
    }
}

/// One option in a single-choice list: a round mark, filled when selected.
fn choice_row(id: impl Into<ElementId>, label: String, selected: bool) -> Stateful<Div> {
    let mark = div()
        .size(scaled_px(14.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(style::accent())
        .when(selected, |mark| mark.bg(style::accent()));
    popup_button(id, "")
        .aria_label(label.clone())
        .role(Role::RadioButton)
        .aria_toggled(selected.into())
        .flex()
        .items_center()
        .gap_2()
        .child(mark)
        .child(label)
}

fn check_row(id: &'static str, label: &'static str, checked: bool) -> Stateful<Div> {
    popup_button(id, "")
        .aria_label(label)
        .role(Role::CheckBox)
        .aria_toggled(checked.into())
        .flex()
        .items_center()
        .gap_2()
        .child(crate::browser::config_page::checkbox_mark(checked))
        .child(label)
}

fn field_label_owned(label: String) -> Div {
    div().text_size(scaled_px(12.)).child(label)
}

pub(super) fn next_item<'a, T: PartialEq>(items: &'a [T], current: Option<&T>) -> Option<&'a T> {
    match current.and_then(|id| items.iter().position(|item| item == id)) {
        Some(index) => items.get(index + 1),
        None => items.first(),
    }
}

fn host_rule(host: &str) -> String {
    // Subdomain labels may hold any character a WHATWG host allows (for example `~`).
    let host = regex::escape(host);
    format!(r"/(?i)^https?://([^/@]*@)?([^./:?#@]+\.)*{host}\.?[:/]/")
}

/// Whether saving `pattern` for `host` replaces the existing rule `existing`.
fn same_site_rule(existing: &str, pattern: &str, host: &str) -> bool {
    existing == pattern || (is_host_rule(pattern, host) && is_host_rule(existing, host))
}

/// Whether `rule` is the host default, including the form saved before symbol labels matched.
fn is_host_rule(rule: &str, host: &str) -> bool {
    let legacy = format!(
        r"/(?i)^https?://([^/@]*@)?([a-z0-9_-]+\.)*{}\.?[:/]/",
        regex::escape(host)
    );
    rule == host_rule(host) || rule == legacy
}

pub(super) fn next_color(current: ContainerColor) -> ContainerColor {
    let colors = [
        ContainerColor::Blue,
        ContainerColor::Turquoise,
        ContainerColor::Green,
        ContainerColor::Yellow,
        ContainerColor::Orange,
        ContainerColor::Red,
        ContainerColor::Pink,
        ContainerColor::Purple,
        ContainerColor::Toolbar,
    ];
    next_item(&colors, Some(&current))
        .copied()
        .unwrap_or(ContainerColor::Blue)
}

#[cfg(test)]
mod tests {
    use super::next_color;
    use super::{host_rule, is_host_rule, next_item, same_site_rule};
    use crate::colors::ContainerColor;
    use crate::panel_layout::MoveRule;

    #[test]
    fn choice_cycles_pass_through_none_and_restart_at_the_first_item() {
        let ids = ["work", "home", "bank"];
        assert_eq!(next_item(&ids, None), Some(&"work"));
        assert_eq!(next_item(&ids, Some(&"work")), Some(&"home"));
        // The last choice cycles to "none" so the user can clear the setting.
        assert_eq!(next_item(&ids, Some(&"bank")), None);
        // A removed choice restarts the cycle.
        assert_eq!(next_item(&ids, Some(&"gone")), Some(&"work"));
        assert_eq!(next_item::<&str>(&[], None), None);
        // Colors never clear: the last one wraps to the first.
        assert_eq!(next_color(ContainerColor::Blue), ContainerColor::Turquoise);
        assert_eq!(next_color(ContainerColor::Purple), ContainerColor::Toolbar);
        assert_eq!(next_color(ContainerColor::Toolbar), ContainerColor::Blue);
    }

    const LEGACY: &str = r"/(?i)^https?://([^/@]*@)?([a-z0-9_-]+\.)*example\.com\.?[:/]/";

    fn matches(pattern: &str, url: &str) -> bool {
        let rule = MoveRule {
            url: pattern.into(),
            ..MoveRule::default()
        };
        rule.matches(url, None, true)
    }

    #[test]
    fn host_default_routes_symbol_subdomains_but_not_lookalike_hosts() {
        let rule = host_rule("example.com");
        for url in [
            "https://example.com/",
            "http://a~b.example.com/x",
            "https://x!y.z.example.com:8443/",
            "https://u:p@example.com./",
        ] {
            assert!(matches(&rule, url), "{url}");
        }
        for url in [
            "https://evilexample.com/",
            "https://example.com.evil.net/",
            "https://other.net/?q=example.com/",
        ] {
            assert!(!matches(&rule, url), "{url}");
        }
        assert!(!matches(LEGACY, "http://a~b.example.com/x"));
    }

    #[test]
    fn saved_legacy_host_defaults_stay_host_defaults() {
        let current = host_rule("example.com");
        assert!(is_host_rule(LEGACY, "example.com"));
        assert!(is_host_rule(&current, "example.com"));
        assert!(!is_host_rule(LEGACY, "other.com"));
        assert!(!is_host_rule("/example/", "example.com"));
        // Saving the default replaces a legacy default on another panel; a custom pattern does not.
        assert!(same_site_rule(LEGACY, &current, "example.com"));
        assert!(!same_site_rule(LEGACY, "/example/", "example.com"));
        assert!(same_site_rule("/example/", "/example/", "example.com"));
        assert!(!same_site_rule("/docs/", &current, "example.com"));
    }
}
