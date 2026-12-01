//! Native viewer for the saved snapshot collection.

mod render;
mod tree;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::Utc;
use gpui_kit::component::input::InputState;
use gpui_kit::*;

use super::{BrowserApp, capture, restore, store};
use crate::snapshots::{Entry, Format, Snapshot, Store, TabKey};
use tree::{FoldsBySnapshot, TreeFolds, toggle};

pub(super) struct Viewer {
    source: WindowId,
    entries: Vec<Entry>,
    active: Option<PathBuf>,
    snapshot: Option<Snapshot>,
    tabs: HashSet<TabKey>,
    folds: FoldsBySnapshot,
    path: Entity<InputState>,
    confirm_remove: bool,
    status: String,
}

impl Viewer {
    pub(super) fn new(source: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut viewer = Self {
            source,
            entries: Vec::new(),
            active: None,
            snapshot: None,
            tabs: HashSet::new(),
            folds: FoldsBySnapshot::new(),
            path: cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/snapshot.json")),
            confirm_remove: false,
            status: String::new(),
        };
        viewer.reload(None, cx);
        viewer
    }

    pub(super) fn reopen(&mut self, source: WindowId, cx: &mut Context<Self>) {
        self.source = source;
        self.reload(self.active.clone(), cx);
    }

    pub(super) fn refresh_after_capture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let previous_latest = self.entries.first().map(|entry| &entry.path);
        let next = if self.active.as_ref() == previous_latest {
            Some(path)
        } else {
            self.active.clone()
        };
        self.reload(next, cx);
    }

    fn reload(&mut self, prefer: Option<PathBuf>, cx: &mut Context<Self>) {
        let entries = match store(cx).list() {
            Ok(entries) => entries,
            Err(error) => return self.report(Err(error), cx),
        };
        let next = prefer.filter(|path| entries.iter().any(|entry| entry.path == *path));
        let next = next.or_else(|| entries.first().map(|entry| entry.path.clone()));
        self.folds
            .retain(|path, _| entries.iter().any(|entry| &entry.path == path));
        self.entries = entries;
        if self.active != next {
            self.activate(next, cx);
        }
        cx.notify();
    }

    fn activate(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.active = path;
        self.snapshot = None;
        self.tabs.clear();
        self.confirm_remove = false;
        self.status.clear();
        if let Some(path) = &self.active {
            match store(cx).read(path) {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(error) => return self.report(Err(error), cx),
            }
        }
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let result = capture(false, cx);
        match result {
            Ok(Some(path)) => self.reload(Some(path), cx),
            Ok(None) => self.report(Ok("No normal windows to capture"), cx),
            Err(error) => self.report(Err(error), cx),
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let result = self
            .entries
            .iter()
            .find(|entry| Some(&entry.path) == self.active.as_ref())
            .context("No snapshot selected")
            .and_then(Entry::remove);
        if result.is_ok() {
            self.reload(None, cx);
        }
        self.report(result.map(|()| "Snapshot removed"), cx);
    }

    fn file_path(&self, cx: &App) -> PathBuf {
        Path::new(self.path.read(cx).value().trim()).to_owned()
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let result = self.read_import(cx);
        match result {
            Ok(path) => self.reload(Some(path), cx),
            Err(error) => self.report(Err(error), cx),
        }
    }

    fn read_import(&self, cx: &App) -> Result<PathBuf> {
        let path = self.file_path(cx);
        anyhow::ensure!(path.is_absolute(), "Use an absolute file path");
        let mut snapshot = Store::read_import(&path)?;
        snapshot.created = Utc::now();
        snapshot.automatic = false;
        store(cx).write_import(&snapshot)
    }

    fn export(&mut self, format: Format, cx: &mut Context<Self>) {
        let full_tree = markdown_full_tree(cx);
        let path = self.file_path(cx);
        let result = self
            .snapshot
            .as_ref()
            .context("No snapshot selected")
            .and_then(|snapshot| snapshot.export(&path, format, full_tree));
        self.report(result.map(|()| "Snapshot exported"), cx);
    }

    fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let text = snapshot.markdown(markdown_full_tree(cx));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.report(Ok("Markdown copied"), cx);
    }

    fn open_windows(&mut self, index: Option<usize>, private: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let result = restore::open_windows(snapshot, index, private, cx);
        self.report(result.map(|()| "Saved windows opened"), cx);
    }

    fn open_panel(&mut self, window: usize, panel: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let result = restore::open_panel(snapshot, window, panel, self.source, cx);
        self.report(result.map(|()| "Saved panel opened"), cx);
    }

    fn open_selected(&mut self, destination: restore::Destination, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let result = restore::open_selected(snapshot, &self.tabs, destination, self.source, cx);
        self.report(result.map(|()| "Selected tabs opened"), cx);
    }

    fn folds(&self) -> Option<&TreeFolds> {
        self.active.as_ref().and_then(|path| self.folds.get(path))
    }

    fn change_folds(&mut self, change: impl FnOnce(&mut TreeFolds), cx: &mut Context<Self>) {
        let Some(path) = self.active.clone() else {
            return;
        };
        change(self.folds.entry(path).or_default());
        cx.notify();
    }

    fn toggle_tab(&mut self, key: TabKey, cx: &mut Context<Self>) {
        let Some(saved) = self
            .snapshot
            .as_ref()
            .and_then(|snap| snap.windows.get(key.0))
        else {
            return;
        };
        let empty_folds = TreeFolds::default();
        let branch = self
            .folds()
            .unwrap_or(&empty_folds)
            .selection_branch(key, saved);
        let select = !self.tabs.contains(&key);
        for id in branch {
            let key = TabKey(key.0, id);
            if select {
                self.tabs.insert(key);
            } else {
                self.tabs.remove(&key);
            }
        }
        cx.notify();
    }

    fn report(&mut self, result: Result<&str>, cx: &mut Context<Self>) {
        self.status = match result {
            Ok(message) => message.into(),
            Err(error) => {
                log::error!("Saved snapshots: {error:#}");
                format!("{error:#}")
            }
        };
        cx.notify();
    }
}

fn markdown_full_tree(cx: &App) -> bool {
    cx.global::<BrowserApp>()
        .profile
        .prefs
        .borrow()
        .bool("snapshots.markdown_full_tree")
}
