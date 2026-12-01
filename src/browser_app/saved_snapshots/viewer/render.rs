use std::collections::HashMap;

use chrono::Local;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Viewer;
use super::restore::Destination;
use crate::session::{PanelSession, TabSession, WindowSession, session_panel_key};
use crate::snapshots::{Format, Snapshot, TabKey, tab_depths};

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_header(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .items_start()
                    .child(self.render_list(cx))
                    .child(self.render_details(cx)),
            )
            .when(!self.status.is_empty(), |view| {
                view.child(div().text_sm().child(self.status.clone()))
            })
    }
}

impl Viewer {
    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(heading("Saved snapshots"))
            .child(
                button("Create snapshot")
                    .on_click(cx.listener(|viewer, _, _, cx| viewer.create(cx))),
            )
            .child(div().text_sm().child("File path"))
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .child(Input::new(&self.path).aria_label("Local snapshot file path")),
            )
            .child(
                button("Import JSON").on_click(cx.listener(|viewer, _, _, cx| viewer.import(cx))),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("snapshot-list")
            .gap_2()
            .w(px(224.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(cx.theme().border)
            .pr_3()
            .child(
                div()
                    .text_sm()
                    .child(format!("{} saved", self.entries.len())),
            )
            .children(self.entries.iter().enumerate().map(|(index, entry)| {
                let path = entry.path.clone();
                let selected = self.active.as_ref() == Some(&entry.path);
                Button::new(("snapshot", index))
                    .label(
                        entry
                            .created
                            .with_timezone(&Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string(),
                    )
                    .selected(selected)
                    .on_click(
                        cx.listener(move |viewer, _, _, cx| {
                            viewer.activate(Some(path.clone()), cx)
                        }),
                    )
            }))
    }

    fn render_details(&self, cx: &mut Context<Self>) -> Div {
        let view = v_flex().flex_1().min_w_0().h_full().gap_3();
        let Some(snapshot) = &self.snapshot else {
            let message = if self.entries.is_empty() {
                "No snapshots. Create one or import a native JSON snapshot."
            } else {
                "This snapshot could not be opened."
            };
            return view.child(message).when(self.active.is_some(), |view| {
                view.child(h_flex().child(self.render_remove(cx)))
            });
        };
        view.child(self.render_snapshot_actions(snapshot, cx))
            .child(self.render_tree(snapshot, cx))
            .when(!self.tabs.is_empty(), |view| {
                view.child(self.render_selection(cx))
            })
    }

    fn render_snapshot_actions(&self, snapshot: &Snapshot, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .child(div().text_sm().child(self.snapshot_summary(snapshot)))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(button("Open all windows").on_click(
                        cx.listener(|viewer, _, _, cx| viewer.open_windows(None, false, cx)),
                    ))
                    .child(
                        button("Export JSON").on_click(
                            cx.listener(|viewer, _, _, cx| viewer.export(Format::Json, cx)),
                        ),
                    )
                    .child(button("Export Markdown").on_click(
                        cx.listener(|viewer, _, _, cx| viewer.export(Format::Markdown, cx)),
                    ))
                    .child(
                        button("Copy Markdown")
                            .on_click(cx.listener(|viewer, _, _, cx| viewer.copy_markdown(cx))),
                    )
                    .child(self.render_remove(cx)),
            )
    }

    fn snapshot_summary(&self, snapshot: &Snapshot) -> String {
        let windows = snapshot.windows.len();
        let tabs: usize = snapshot
            .windows
            .iter()
            .map(|window| window.tabs.len())
            .sum();
        let capture = if snapshot.automatic {
            "Automatic"
        } else {
            "Manual"
        };
        let size = self
            .entries
            .iter()
            .find(|entry| Some(&entry.path) == self.active.as_ref())
            .map_or(0, |entry| entry.size);
        let windows = count_label(windows, "window", "windows");
        let tabs = count_label(tabs, "tab", "tabs");
        format!("{capture} · {windows} · {tabs} · {size} bytes")
    }

    fn render_remove(&self, cx: &mut Context<Self>) -> Button {
        if self.confirm_remove {
            return button("Confirm removal")
                .on_click(cx.listener(|viewer, _, _, cx| viewer.remove(cx)));
        }
        button("Remove snapshot").on_click(cx.listener(|viewer, _, _, cx| {
            viewer.confirm_remove = true;
            cx.notify();
        }))
    }

    fn render_selection(&self, cx: &mut Context<Self>) -> Div {
        let actions = [
            ("Open in current panel", Destination::SourcePanel),
            ("Open in new window", Destination::NewWindow),
            ("Open in private window", Destination::PrivateWindow),
        ];
        h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(format!("{} selected", self.tabs.len()))
            .children(actions.map(|(label, destination)| {
                button(label).on_click(
                    cx.listener(move |viewer, _, _, cx| viewer.open_selected(destination, cx)),
                )
            }))
            .child(
                button("Clear selection").on_click(cx.listener(|viewer, _, _, cx| {
                    viewer.tabs.clear();
                    cx.notify();
                })),
            )
    }

    fn render_tree(&self, snapshot: &Snapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let names: HashMap<_, _> = snapshot
            .panels
            .iter()
            .map(|panel| (session_panel_key(panel.id), panel.name.as_str()))
            .collect();
        v_flex()
            .id("snapshot-tree")
            .gap_4()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(
                snapshot
                    .windows
                    .iter()
                    .enumerate()
                    .map(|(index, saved)| self.render_window(index, saved, &names, cx)),
            )
    }

    fn render_window(
        &self,
        index: usize,
        saved: &WindowSession,
        names: &HashMap<String, &str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let depths = tab_depths(saved);
        let mut tabs_by_panel: HashMap<&str, Vec<&TabSession>> = HashMap::new();
        for tab in &saved.tabs {
            tabs_by_panel.entry(&tab.panel).or_default().push(tab);
        }
        v_flex()
            .id(("saved-window", index))
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .pt_2()
            .child(render_window_header(index, cx))
            .children(saved.panels.iter().map(|panel| {
                let name = names.get(&panel.id).copied().unwrap_or(&panel.id);
                let tabs = tabs_by_panel
                    .get(panel.id.as_str())
                    .map_or(&[][..], Vec::as_slice);
                self.render_panel(index, panel, name, tabs, &depths, cx)
            }))
    }

    fn render_panel(
        &self,
        index: usize,
        panel: &PanelSession,
        name: &str,
        tabs: &[&TabSession],
        depths: &HashMap<u64, usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(panel.id.clone());
        v_flex()
            .id(key.clone())
            .pl_3()
            .gap_1()
            .min_w_0()
            .child(render_panel_heading(index, key, name, tabs.len(), cx))
            .children(
                tabs.iter()
                    .map(|tab| self.render_tab(TabKey(index, tab.id), tab, depths[&tab.id], cx)),
            )
    }

    fn render_tab(
        &self,
        key: TabKey,
        tab: &TabSession,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.tabs.contains(&key);
        let label = if selected { "Selected" } else { "Select" };
        let space = px(12.) * depth.min(12) as f32;
        h_flex()
            .id(("saved-tab", key.1 as usize))
            .gap_2()
            .min_w_0()
            .pl(space)
            .items_center()
            .child(
                button(label)
                    .selected(selected)
                    .on_click(cx.listener(move |viewer, _, _, cx| viewer.toggle_tab(key, cx))),
            )
            .child(render_tab_label(tab, cx))
    }
}

fn render_window_header(index: usize, cx: &mut Context<Viewer>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(heading(format!("Window {}", index + 1)))
        .child(button("Open window").on_click(
            cx.listener(move |viewer, _, _, cx| viewer.open_windows(Some(index), false, cx)),
        ))
        .child(button("Open as private").on_click(
            cx.listener(move |viewer, _, _, cx| viewer.open_windows(Some(index), true, cx)),
        ))
}

fn render_panel_heading(
    index: usize,
    key: SharedString,
    name: &str,
    tabs: usize,
    cx: &mut Context<Viewer>,
) -> Div {
    let count = count_label(tabs, "tab", "tabs");
    h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{name} · {count}")),
        )
        .when(tabs > 0, |row| {
            row.child(
                button("Open panel").on_click(
                    cx.listener(move |viewer, _, _, cx| viewer.open_panel(index, &key, cx)),
                ),
            )
        })
}

fn render_tab_label(tab: &TabSession, cx: &App) -> Div {
    let title = tab.custom_title.as_deref().unwrap_or(&tab.title);
    let title = if title.is_empty() { &tab.url } else { title };
    let marker = if tab.pinned {
        "Pinned · "
    } else if tab.folded {
        "Folded · "
    } else {
        ""
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .child(div().text_sm().truncate().child(format!("{marker}{title}")))
        .child(
            div()
                .text_xs()
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child(tab.url.clone()),
        )
}

fn count_label(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{count} {noun}")
}

fn button(label: &'static str) -> Button {
    Button::new(label).label(label).small()
}

fn heading(title: impl Into<SharedString>) -> Div {
    div()
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.into())
}
