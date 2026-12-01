use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Component, Path};

use anyhow::{Context as _, Result, ensure};
use chrono::Local;
use chrono::format::{Item, StrftimeItems};

use super::{Snapshot, TabKey, tab_depths};
use crate::prefs::Prefs;
use crate::session::{TabSession, WindowSession, session_panel_key};

#[derive(Clone, Copy)]
pub(crate) enum Format {
    Json,
    Markdown,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "md",
        }
    }
}

impl Snapshot {
    pub(crate) fn export(&self, path: &Path, format: Format, full_tree: bool) -> Result<()> {
        ensure!(path.is_absolute(), "Use an absolute file path");
        ensure!(
            path.file_name().is_some_and(|name| name != "session.json"),
            "Use a file name other than session.json"
        );
        super::store::write_new(path, &self.export_bytes(format, full_tree)?)
    }

    fn export_bytes(&self, format: Format, full_tree: bool) -> Result<Vec<u8>> {
        match format {
            Format::Json => Ok(serde_json::to_vec_pretty(self)?),
            Format::Markdown => Ok(self.markdown(full_tree).into_bytes()),
        }
    }

    pub(crate) fn markdown(&self, full_tree: bool) -> String {
        let date = self
            .created
            .with_timezone(&Local)
            .format("%Y.%m.%d - %H:%M:%S");
        let mut output = format!("# {date}\n");
        let mut names = HashMap::new();
        for panel in &self.panels {
            names.insert(session_panel_key(panel.id), panel.name.as_str());
        }
        for (index, window) in self.windows.iter().enumerate() {
            append_window(
                &mut output,
                index,
                window,
                &names,
                &self.global_pins,
                full_tree,
            );
        }
        output
    }
}

fn append_window(
    output: &mut String,
    number: usize,
    window: &WindowSession,
    names: &HashMap<String, &str>,
    global_pins: &BTreeSet<TabKey>,
    full_tree: bool,
) {
    let window_bullet = if full_tree { "- " } else { "" };
    let panel_bullet = if full_tree { "  - " } else { "" };
    let tab_level = if full_tree { 2 } else { 0 };
    let depths = tab_depths(window);
    let display_number = number + 1;
    writeln!(output, "\n{window_bullet}## Window {display_number}").expect("write to String");
    let global = |tab: &TabSession| global_pins.contains(&TabKey(number, tab.id));
    let mut pins = window.tabs.iter().filter(|tab| global(tab)).peekable();
    if pins.peek().is_some() {
        writeln!(output, "{panel_bullet}### Global pinned tabs").expect("write to String");
        for tab in pins {
            append_tab(output, tab, tab_level);
        }
    }
    for panel in &window.panels {
        let name = names.get(&panel.id).copied().unwrap_or(&panel.id);
        writeln!(output, "{panel_bullet}### {}", escape_title(name)).expect("write to String");
        for tab in window
            .tabs
            .iter()
            .filter(|tab| tab.panel == panel.id && !global(tab))
        {
            append_tab(output, tab, depths[&tab.id] + tab_level);
        }
    }
}

fn append_tab(output: &mut String, tab: &TabSession, depth: usize) {
    let title = tab.custom_title.as_deref().unwrap_or(&tab.title);
    let title = if title.is_empty() { &tab.url } else { title };
    let pin = if tab.pinned { "📌 " } else { "" };
    let url = tab
        .url
        .replace(['\r', '\n'], "")
        .replace('<', "%3C")
        .replace('>', "%3E");
    writeln!(
        output,
        "{}- {pin}[{}](<{url}>)",
        "  ".repeat(depth),
        escape_title(title)
    )
    .expect("write to String");
}

fn escape_title(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

pub(crate) fn export_auto(snapshot: &Snapshot, prefs: &Prefs) -> Result<()> {
    let downloads = glib::user_special_dir(glib::UserDirectory::Downloads)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join("Downloads")))
        .context("Downloads directory is not set")?;
    export_to_downloads(snapshot, prefs, &downloads)
}

pub(super) fn export_to_downloads(
    snapshot: &Snapshot,
    prefs: &Prefs,
    downloads: &Path,
) -> Result<()> {
    let base = export_base(snapshot, prefs.str("snapshots.export_path"))?;
    let formats: &[_] = match prefs.str("snapshots.export_type") {
        "md" => &[Format::Markdown],
        "both" => &[Format::Json, Format::Markdown],
        _ => &[Format::Json],
    };
    for &format in formats {
        let path = downloads.join(format!("{base}.{}", format.extension()));
        let bytes = snapshot.export_bytes(format, prefs.bool("snapshots.markdown_full_tree"))?;
        super::store::write_auto_export(&path, &bytes)?;
    }
    Ok(())
}

pub(super) fn export_base(snapshot: &Snapshot, template: &str) -> Result<String> {
    let mut items = Vec::new();
    let mut rest = template;
    while let Some((literal, token)) = rest.split_once('%') {
        items.push(Item::Literal(literal));
        let (specifier, remaining) = token
            .split_at_checked(1)
            .context("Invalid snapshot export date token")?;
        items.extend(StrftimeItems::new(translate_date_token(specifier)?));
        rest = remaining;
    }
    items.push(Item::Literal(rest));
    let rendered = snapshot
        .created
        .with_timezone(&Local)
        .format_with_items(items.iter())
        .to_string();
    let rendered = rendered
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    let path = Path::new(&rendered);
    ensure!(
        !rendered.is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Export path must stay under Downloads"
    );
    Ok(rendered)
}

fn translate_date_token(token: &str) -> Result<&'static str> {
    Ok(match token {
        "Y" => "%Y",
        "M" => "%m",
        "D" => "%d",
        "h" => "%H",
        "m" => "%M",
        "s" => "%S",
        "%" => "%%",
        _ => anyhow::bail!("Invalid snapshot export date token %{token}"),
    })
}
