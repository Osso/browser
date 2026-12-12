//! Native Settings tools that do not belong in the scalar preference table.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use super::storage::{self, StorageEntry};
use super::*;
use crate::browser::appearance::{SidebarAppearance, variables::StyleVariables};

const STYLE_EXAMPLE: &str = "--frame-bg: #282828; --frame-fg: #ccc; --toolbar-bg: #323232; --toolbar-fg: #eee; --active-el-bg: #ffffff24; --active-el-fg: #fff;";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Utility {
    #[default]
    Preferences,
    Backup,
    Storage,
    Styles,
    Certificates,
}

pub(super) struct ConfigUtilities {
    pub(super) view: Utility,
    path: Entity<InputState>,
    text: Entity<TextareaState>,
    categories: [bool; Prefs::BACKUP_CATEGORIES.len()],
    status: String,
    group_style: bool,
    confirm_clear: bool,
    clearing_favicons: bool,
    profile: Vec<StorageEntry>,
}

impl ConfigUtilities {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ConfigPage>) -> Self {
        Self {
            view: Utility::Preferences,
            path: cx.new(|cx| InputState::new(window, cx).placeholder("Path to a local JSON file")),
            text: cx.new(|cx| TextareaState::new(window, cx).rows(6)),
            categories: [false; Prefs::BACKUP_CATEGORIES.len()],
            status: String::new(),
            group_style: false,
            confirm_clear: false,
            clearing_favicons: false,
            profile: Vec::new(),
        }
    }

    pub(super) fn observe_text(
        &self,
        window: &Window,
        cx: &mut Context<ConfigPage>,
    ) -> Subscription {
        cx.subscribe_in(&self.text, window, |page, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) && page.utilities.view == Utility::Styles {
                cx.notify();
            }
        })
    }

    fn select_categories(&self) -> Vec<&'static str> {
        Prefs::BACKUP_CATEGORIES
            .iter()
            .copied()
            .zip(self.categories)
            .filter_map(|(category, selected)| selected.then_some(category))
            .collect()
    }

    fn style_key(&self) -> &'static str {
        if self.group_style {
            "sidebar.group_style_variables"
        } else {
            "sidebar.style_variables"
        }
    }
}

impl ConfigPage {
    pub(super) fn select_utility(
        &mut self,
        view: Utility,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit = None;
        self.utilities.view = view;
        self.utilities.status.clear();
        self.utilities.confirm_clear = false;
        match view {
            Utility::Backup => {
                self.utilities.categories.fill(false);
                self.write_utility_text("", window, cx);
            }
            Utility::Styles => self.load_style_draft(window, cx),
            Utility::Storage => self.refresh_storage(),
            Utility::Certificates => self.refresh_certificates(cx),
            Utility::Preferences => self.focus(window, cx),
        }
        cx.notify();
    }

    pub(super) fn render_utility_buttons(&self, cx: &mut Context<Self>) -> Div {
        h_flex().gap_1().flex_wrap().children(
            [
                (Utility::Preferences, "Preferences"),
                (Utility::Backup, "Config backup"),
                (Utility::Storage, "Local storage"),
                (Utility::Styles, "Sidebar styles"),
                (Utility::Certificates, "Certificates"),
            ]
            .map(|(view, label)| {
                utility_button(label)
                    .selected(self.utilities.view == view)
                    .on_click(
                        cx.listener(move |page, _, window, cx| {
                            page.select_utility(view, window, cx)
                        }),
                    )
            }),
        )
    }

    pub(super) fn render_utility(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("config-utility")
            .gap_3()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(match self.utilities.view {
                Utility::Backup => self.render_backup(window, cx),
                Utility::Styles => self.render_styles(window, cx),
                Utility::Storage => self.render_storage(cx),
                Utility::Certificates => self.render_certificates(cx),
                Utility::Preferences => unreachable!("preferences use the table"),
            })
            .child(
                div()
                    .text_color(style::frame_fg())
                    .child(self.utilities.status.clone()),
            )
    }

    fn write_utility_text(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.utilities.text.update(cx, |editor, cx| {
            editor.set_value(text.to_owned(), window, cx)
        });
    }

    fn utility_report(&mut self, result: Result<&str, String>, cx: &mut Context<Self>) {
        self.utilities.status = match result {
            Ok(message) => message.to_owned(),
            Err(error) => error,
        };
        cx.notify();
    }

    fn render_backup(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        v_flex().gap_3()
            .child(utility_heading("Local config backup"))
            .child("Select the categories to export or restore. Restore replaces only the selected categories. Restart the browser to apply restored panel, container and favicon data to open windows. Container exports can include proxy credentials.")
            .child(self.render_categories(cx))
            .child(config_input(&self.utilities.path, "Local JSON file path", window, cx))
            .child(utility_editor(&self.utilities.text, "Backup JSON"))
            .child(self.render_backup_actions(cx))
    }

    fn render_categories(&self, cx: &mut Context<Self>) -> Div {
        let categories =
            Prefs::BACKUP_CATEGORIES
                .iter()
                .copied()
                .enumerate()
                .map(|(index, label)| {
                    let checked = self.utilities.categories[index];
                    let toggle = cx.listener(move |page, state: &CheckboxState, _, cx| {
                        page.utilities.categories[index] = *state == CheckboxState::Checked;
                        cx.notify();
                    });
                    Checkbox::new(label)
                        .checked(checked)
                        .accessibility_label(label)
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_1()
                        .border_1()
                        .border_color(rgba(TRANSPARENT))
                        .focus_visible(|checkbox| checkbox.border_color(style::accent()))
                        .child(checkbox_mark(checked))
                        .child(label)
                        .on_change(move |state, _, window, cx| toggle(&state, window, cx))
                });
        h_flex().gap_3().flex_wrap().children(categories)
    }

    fn render_backup_actions(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(utility_button("Export selected").on_click(cx.listener(Self::export_backup)))
            .child(utility_button("Save JSON file").on_click(cx.listener(Self::save_backup_file)))
            .child(utility_button("Open JSON file").on_click(cx.listener(Self::open_backup_file)))
            .child(utility_button("Restore selected").on_click(cx.listener(Self::restore_backup)))
    }

    fn export_backup(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let categories = self.utilities.select_categories();
        let result = crate::session::default_path()
            .map_err(|error| error.to_string())
            .and_then(|path| self.prefs.borrow().export_backup(&categories, &path));
        let result = result.map(|text| {
            self.write_utility_text(&text, window, cx);
            "Backup ready. Inspect the JSON or save it to a new file."
        });
        self.utility_report(result, cx);
    }

    fn restore_backup(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let categories = self.utilities.select_categories();
        let text = self.utilities.text.read(cx).value();
        let result = crate::session::default_path()
            .map_err(|error| error.to_string())
            .and_then(|path| {
                self.prefs
                    .borrow_mut()
                    .restore_backup(&text, &categories, &path)
            });
        let result = result.map(|changed| {
            for name in changed {
                cx.emit(ConfigEvent::Changed(name));
            }
            "Restored selected categories."
        });
        self.utility_report(result, cx);
    }

    fn save_backup_file(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.utilities.text.read(cx).value();
        let path = self.utilities.path.read(cx).value();
        self.utility_report(
            write_backup_file(path.trim(), &text).map(|()| "Saved JSON file."),
            cx,
        );
    }

    fn open_backup_file(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.utilities.path.read(cx).value();
        let result = fs::read_to_string(path.trim())
            .map(|text| {
                self.write_utility_text(&text, window, cx);
                "Loaded JSON text. Select the categories to restore."
            })
            .map_err(|error| format!("Open JSON file {path:?}: {error}"));
        self.utility_report(result, cx);
    }

    fn render_styles(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        v_flex().gap_3()
            .child(utility_heading("Style variables"))
            .child(self.render_style_targets(cx))
            .child(self.render_style_actions(cx))
            .child("Use a named color, hex, RGB, or HSL value. These variables style native controls; CSS selectors are not supported.")
            .child(div().font_family("monospace").text_color(style::dim_fg()).child(STYLE_EXAMPLE))
            .child(utility_editor(&self.utilities.text, "Color declarations"))
            .child(self.render_style_preview(window, cx))
    }

    fn render_style_actions(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(utility_button("Apply styles").on_click(cx.listener(Self::apply_style_draft)))
            .child(utility_button("Reset styles").on_click(cx.listener(Self::reset_style_draft)))
    }

    fn render_style_targets(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_1()
            .children(
                [(false, "Sidebar"), (true, "Group page")].map(|(group, label)| {
                    utility_button(label)
                        .selected(self.utilities.group_style == group)
                        .on_click(cx.listener(move |page, _, window, cx| {
                            page.utilities.group_style = group;
                            page.load_style_draft(window, cx);
                            cx.notify();
                        }))
                }),
            )
    }

    fn render_style_preview(&self, window: &Window, cx: &App) -> Div {
        let draft = self.utilities.text.read(cx).value();
        let vars = match StyleVariables::parse(&draft) {
            Ok(vars) => vars,
            Err(error) => return div().text_color(style::frame_fg()).child(error),
        };
        let appearance = SidebarAppearance::read(&self.prefs.borrow(), window.appearance())
            .with_color_variables(vars);
        v_flex()
            .w(scaled_px(220.))
            .p_2()
            .gap_1()
            .bg(appearance.frame_bg())
            .text_color(appearance.frame_fg())
            .text_size(appearance.tab_font())
            .child(
                div()
                    .p_1()
                    .bg(appearance.toolbar_bg())
                    .text_color(appearance.toolbar_fg())
                    .child("Preview"),
            )
            .child(
                div()
                    .p_1()
                    .bg(appearance.active_bg())
                    .text_color(appearance.tab_fg(true))
                    .child("Highlighted tab"),
            )
            .child(div().p_1().child("Other tab"))
    }

    fn load_style_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.utilities.status.clear();
        let text = self
            .prefs
            .borrow()
            .str(self.utilities.style_key())
            .to_owned();
        self.write_utility_text(&text, window, cx);
    }

    fn apply_style_draft(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.utilities.text.read(cx).value();
        let key = self.utilities.style_key();
        let result = StyleVariables::parse(&text).and_then(|_| {
            self.prefs
                .borrow_mut()
                .set(key, PrefValue::Str(text.to_string()))
        });
        self.report_style_change(key, result, cx);
    }

    fn reset_style_draft(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.utilities.style_key();
        let result = self.prefs.borrow_mut().reset(key);
        if result.is_ok() {
            self.write_utility_text("", window, cx);
        }
        self.report_style_change(key, result, cx);
    }

    fn report_style_change(
        &mut self,
        key: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let result = result.map(|()| {
            cx.emit(ConfigEvent::Changed(key.to_owned()));
            "Styles updated."
        });
        self.utility_report(result, cx);
    }

    fn render_storage(&self, cx: &mut Context<Self>) -> Div {
        let text = {
            #[cfg(feature = "bookmarks")]
            {
                "The favicon action does not remove browsing history, cookies, session data, or bookmarks."
            }
            #[cfg(not(feature = "bookmarks"))]
            {
                "The favicon action does not remove browsing history, cookies, or session data."
            }
        };
        v_flex()
            .gap_3()
            .child(utility_heading("Local profile storage"))
            .child(text)
            .child(self.render_storage_actions(cx))
            .children(self.utilities.profile.iter().map(render_storage_entry))
    }

    fn render_storage_actions(&self, cx: &mut Context<Self>) -> Div {
        let confirm = self.utilities.confirm_clear;
        let clear = if confirm {
            "Confirm clear favicon cache"
        } else {
            "Clear favicon cache"
        };
        h_flex()
            .gap_2()
            .child(
                utility_button("Refresh storage").on_click(cx.listener(|page, _, _, cx| {
                    page.refresh_storage();
                    cx.notify();
                })),
            )
            .when(!self.utilities.clearing_favicons, |row| {
                row.child(utility_button(clear).on_click(cx.listener(Self::clear_favicon_cache)))
            })
            .when(confirm, |row| {
                row.child(
                    utility_button("Cancel clear").on_click(cx.listener(|page, _, _, cx| {
                        page.utilities.confirm_clear = false;
                        cx.notify();
                    })),
                )
            })
    }

    fn refresh_storage(&mut self) {
        match storage::inspect_profile(self.prefs.borrow().local_path()) {
            Ok(profile) => self.utilities.profile = profile,
            Err(error) => self.utilities.status = error,
        }
    }

    fn clear_favicon_cache(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.utilities.confirm_clear {
            self.utilities.confirm_clear = true;
            cx.notify();
            return;
        }
        self.utilities.confirm_clear = false;
        self.utilities.clearing_favicons = true;
        self.utility_report(
            Ok("Clearing favicon caches. Use the sidebar notice to cancel."),
            cx,
        );
        cx.emit(ConfigEvent::ClearFavicons);
    }

    pub(in crate::browser) fn favicon_clear_finished(
        &mut self,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        self.utilities.clearing_favicons = false;
        if self.utilities.view != Utility::Storage {
            return;
        }
        self.refresh_storage();
        let status = result.map(|finished| {
            if finished {
                "Removed cached session icons and requested WebKit favicon clearing."
            } else {
                "Canceled remaining favicon work. Already deleted icons are not restored."
            }
        });
        self.utility_report(status, cx);
    }
}

fn render_storage_entry(entry: &StorageEntry) -> Div {
    v_flex()
        .gap_1()
        .p_2()
        .border_b_1()
        .border_color(style::indent_line())
        .child(
            h_flex()
                .justify_between()
                .child(entry.label)
                .child(entry.size.clone()),
        )
        .child(
            div()
                .text_color(style::dim_fg())
                .truncate()
                .child(entry.path.display().to_string()),
        )
}

fn utility_button(label: &'static str) -> Button {
    Button::new(label).label(label).small()
}

fn utility_heading(label: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_lg()
        .child(label)
}

fn utility_editor(state: &Entity<TextareaState>, label: &'static str) -> Textarea {
    Textarea::new(state)
        .aria_label(label)
        .h(scaled_px(144.))
        .bg(style::address_bg())
}

fn write_backup_file(path: &str, text: &str) -> Result<(), String> {
    let _: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Read JSON: {error}"))?;
    let path = Path::new(path);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("Enter a local file path including its directory.")?;
    let write = || -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    };
    write().map_err(|error| format!("Save {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::write_backup_file;
    use std::fs;

    #[test]
    fn backup_files_are_new_valid_json_files_in_an_existing_directory() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("backup.json");
        let path_text = path.to_str().unwrap();
        write_backup_file(path_text, r#"{"version":1}"#).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version":1}"#);

        // An existing file is never replaced, and no temporary file is left.
        let error = write_backup_file(path_text, "{}").unwrap_err();
        assert!(error.starts_with(&format!("Save {path_text}: ")), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version":1}"#);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);

        let other = root.path().join("other.json");
        let error = write_backup_file(other.to_str().unwrap(), "{").unwrap_err();
        assert!(error.starts_with("Read JSON: "), "{error}");
        assert!(!other.exists());
        assert_eq!(
            write_backup_file("backup.json", "{}").unwrap_err(),
            "Enter a local file path including its directory."
        );
    }
}
