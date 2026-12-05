//! Deterministic generated snapshots checked against their storage and export contracts.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, TimeDelta};

use super::{Identity, Limit, Snapshot, Store, TabKey, select_tabs};
use crate::containers::ContainerColor;
use crate::panel_layout::{Panel, PanelLayout};
use crate::session::{PanelSession, TabId, TabSession, WindowSession, session_panel_key};

const SEEDS: u64 = 500;
const TITLES: &[&str] = &[
    "",
    "plain",
    "[draft]\\notes\n次",
    "\\[x]\\",
    "字\r\n📚",
    "][",
    "end\\",
];
const URL_SUFFIXES: &[&str] = &["", " space (draft)", "<markup>", "\r\nline", "[x]\\ (é)"];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn title(&mut self) -> String {
        TITLES[self.below(TITLES.len())].into()
    }
}

fn generate_tab(rng: &mut Rng, window: usize, panel: &str, id: TabId) -> TabSession {
    let suffix = URL_SUFFIXES[rng.below(URL_SUFFIXES.len())];
    TabSession {
        id,
        panel: panel.into(),
        title: rng.title(),
        custom_title: rng.coin().then(|| rng.title()),
        url: format!("https://example.test/{window}/{id}/{suffix}"),
        container: [None, Some("work".into()), Some("study".into())][rng.below(3)].clone(),
        color: rng.coin().then(|| rng.below(0x1000000) as u32),
        keep_loaded: rng.coin(),
        ..TabSession::default()
    }
}

fn next_id(tabs: &[TabSession]) -> TabId {
    // Reuse IDs across windows, but leave gaps within each window.
    10 + tabs.len() as TabId * 3
}

fn append_tree(rng: &mut Rng, window: usize, panel: &PanelSession, tabs: &mut Vec<TabSession>) {
    let mut ancestors = Vec::new();
    for _ in 0..rng.below(6) {
        let depth = rng.below(ancestors.len() + 1);
        ancestors.truncate(depth);
        let mut tab = generate_tab(rng, window, &panel.id, next_id(tabs));
        tab.parent = ancestors.last().copied();
        ancestors.push(tab.id);
        tabs.push(tab);
    }
}

fn mark_folds(rng: &mut Rng, tabs: &mut [TabSession]) {
    for index in 0..tabs.len().saturating_sub(1) {
        if tabs[index + 1].parent == Some(tabs[index].id) {
            tabs[index].folded = rng.coin();
        }
    }
}

fn generate_window(rng: &mut Rng, window: usize, panels: &[Panel]) -> WindowSession {
    let mut panels: Vec<_> = panels
        .iter()
        .map(|panel| PanelSession {
            id: session_panel_key(panel.id),
            active_tab: None,
            hidden: panel.id != 0 && rng.coin(),
        })
        .collect();
    let mut tabs = Vec::new();
    for _ in 0..1 + rng.below(4) {
        let panel = &panels[rng.below(panels.len())];
        let mut pin = generate_tab(rng, window, &panel.id, next_id(&tabs));
        pin.pinned = true;
        tabs.push(pin);
    }
    for panel in &mut panels {
        append_tree(rng, window, panel, &mut tabs);
        panel.active_tab = tabs
            .iter()
            .rev()
            .find(|tab| tab.panel == panel.id)
            .map(|tab| tab.id);
    }
    mark_folds(rng, &mut tabs);
    WindowSession {
        active_panel: panels[0].id.clone(),
        active_tab: panels[0].active_tab,
        panels,
        tabs,
    }
}

fn generate_snapshot(rng: &mut Rng) -> Snapshot {
    let layout = PanelLayout::default();
    let panels = layout.panels()[..2 + rng.below(3)].to_vec();
    let containers = ["work", "study"]
        .into_iter()
        .map(|id| Identity {
            id: id.into(),
            name: rng.title(),
            color: ContainerColor::Blue,
            icon: "book".into(),
        })
        .collect();
    let windows = (0..2 + rng.below(2))
        .map(|index| generate_window(rng, index, &panels))
        .collect();
    let mut snapshot = Snapshot::new(
        DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        rng.coin(),
        panels,
        containers,
        windows,
    );
    for (index, window) in snapshot.windows.iter().enumerate() {
        snapshot.global_pins.extend(
            window
                .tabs
                .iter()
                .filter(|tab| tab.pinned && rng.coin())
                .map(|tab| TabKey(index, tab.id)),
        );
    }
    snapshot
}

fn random_selection(rng: &mut Rng, snapshot: &Snapshot) -> HashSet<TabKey> {
    let density = rng.below(5);
    snapshot
        .windows
        .iter()
        .enumerate()
        .flat_map(|(index, window)| window.tabs.iter().map(move |tab| TabKey(index, tab.id)))
        .filter(|_| rng.below(4) < density)
        .collect()
}

/// Walk the original parent chain instead of copying the selection algorithm.
fn selected_parent(
    tab: &TabSession,
    window: &WindowSession,
    remapped: &HashMap<TabId, TabId>,
) -> Option<TabId> {
    let mut parent = tab.parent;
    while let Some(id) = parent {
        if let Some(&new_id) = remapped.get(&id) {
            return Some(new_id);
        }
        parent = window.tabs.iter().find(|tab| tab.id == id).unwrap().parent;
    }
    None
}

fn check_selection(snapshot: &Snapshot, selected: &HashSet<TabKey>) -> Result<()> {
    let actual = select_tabs(&snapshot.windows, selected);
    ensure!(actual.len() == selected.len(), "selected count differs");
    let mut index = 0;
    for (window_index, window) in snapshot.windows.iter().enumerate() {
        let mut remapped = HashMap::new();
        for source in window
            .tabs
            .iter()
            .filter(|tab| selected.contains(&TabKey(window_index, tab.id)))
        {
            let id = index as TabId + 1;
            let parent = selected_parent(source, window, &remapped);
            let expected = TabSession {
                id,
                parent,
                ..source.clone()
            };
            ensure!(
                actual[index] == expected,
                "selection of window {window_index}, tab {}: expected {expected:?}, got {:?}",
                source.id,
                actual[index]
            );
            remapped.insert(source.id, id);
            index += 1;
        }
    }
    Ok(())
}

fn normalized_url(url: &str) -> String {
    url.replace(['\r', '\n'], "")
        .replace('<', "%3C")
        .replace('>', "%3E")
}

fn display_title(tab: &TabSession) -> String {
    let title = tab.custom_title.as_deref().unwrap_or(&tab.title);
    let label = if title.is_empty() { &tab.url } else { title };
    label.replace(['\r', '\n'], " ")
}

/// Decode only the link-label escapes, rejecting bare brackets and backslashes.
fn parse_link_label(text: &str) -> Result<(String, &str)> {
    let mut chars = text.char_indices();
    let mut title = String::new();
    while let Some((index, ch)) = chars.next() {
        match ch {
            ']' => return Ok((title, &text[index + 1..])),
            '[' => anyhow::bail!("unescaped opening bracket in {text:?}"),
            '\\' => {
                let (_, escaped) = chars.next().context("trailing backslash")?;
                ensure!(
                    matches!(escaped, '\\' | '[' | ']'),
                    "invalid escape in {text:?}"
                );
                title.push(escaped);
            }
            _ => title.push(ch),
        }
    }
    anyhow::bail!("missing closing bracket in {text:?}")
}

fn check_link(line: &str, expected: &mut HashMap<String, &TabSession>) -> Result<()> {
    let text = line.strip_prefix("- ").context("missing link bullet")?;
    let (pinned, text) = text
        .strip_prefix("📌 ")
        .map_or((false, text), |text| (true, text));
    let label = text.strip_prefix('[').context("missing link label")?;
    let (title, target) = parse_link_label(label)?;
    let url = target
        .strip_prefix("(<")
        .and_then(|url| url.strip_suffix(">)"))
        .context("invalid link target")?;
    ensure!(
        !url.contains(['<', '>', '\n', '\r']),
        "raw delimiters in {url:?}"
    );
    let tab = expected
        .remove(url)
        .with_context(|| format!("unexpected or duplicate URL {url:?}"))?;
    ensure!(
        title == display_title(tab),
        "wrong label for {url}: {title:?}"
    );
    ensure!(pinned == tab.pinned, "wrong pin marker for {url}");
    Ok(())
}

fn check_markdown(snapshot: &Snapshot, full_tree: bool) -> Result<()> {
    let mut expected: HashMap<_, _> = snapshot
        .windows
        .iter()
        .flat_map(|window| &window.tabs)
        .map(|tab| (normalized_url(&tab.url), tab))
        .collect();
    let heading_count = 1
        + snapshot.windows.len()
        + snapshot
            .windows
            .iter()
            .map(|window| window.panels.len())
            .sum::<usize>()
        + snapshot
            .global_pins
            .iter()
            .map(|key| key.0)
            .collect::<HashSet<_>>()
            .len();
    let rendered = snapshot.markdown(full_tree);
    ensure!(
        rendered.lines().count() == expected.len() + heading_count + snapshot.windows.len(),
        "incorrect Markdown line count\n{rendered}"
    );
    let mut headings = 0;
    for line in rendered
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::trim_start)
    {
        if line.starts_with('#') || line.starts_with("- #") {
            headings += 1;
        } else {
            check_link(line, &mut expected).with_context(|| format!("Markdown line {line:?}"))?;
        }
    }
    ensure!(
        headings == heading_count,
        "incorrect Markdown heading count"
    );
    ensure!(expected.is_empty(), "missing URLs {:?}", expected.keys());
    Ok(())
}

fn random_limit(rng: &mut Rng, log: &mut Vec<String>) -> Limit {
    match rng.below(4) {
        0 => {
            log.push("prune Unlimited".into());
            Limit::Unlimited
        }
        1 => {
            let count = rng.below(5) as u64;
            log.push(format!("prune Count({count})"));
            Limit::Count(count)
        }
        2 => {
            let bytes = rng.below(120_000) as u64;
            log.push(format!("prune Bytes({bytes})"));
            Limit::Bytes(bytes)
        }
        _ => {
            let seconds = rng.below(240) as u64;
            log.push(format!("prune Age({seconds}s)"));
            Limit::Age(Duration::from_secs(seconds))
        }
    }
}

/// Prepare older files once; the generated snapshot is durably written for every seed.
fn write_older_fixtures(directory: &Path) -> Result<[PathBuf; 2]> {
    let store = Store::beside_session(&directory.join("session.json"));
    let mut snapshot = generate_snapshot(&mut Rng::new(0));
    let now = snapshot.created;
    let mut write = |age| {
        snapshot.created = now - TimeDelta::seconds(age);
        store.write_import(&snapshot)
    };
    Ok([write(60)?, write(120)?])
}

fn copy_older_fixtures(newest: &Path, fixtures: &[PathBuf; 2]) -> Result<[PathBuf; 2]> {
    let copy = |source: &Path| -> Result<PathBuf> {
        let destination = newest.with_file_name(source.file_name().unwrap());
        fs::copy(source, &destination)?;
        Ok(destination)
    };
    Ok([copy(&fixtures[0])?, copy(&fixtures[1])?])
}

fn check_store(
    snapshot: &Snapshot,
    fixtures: &[PathBuf; 2],
    rng: &mut Rng,
    log: &mut Vec<String>,
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let session = dir.path().join("session.json");
    let store = Store::beside_session(&session);
    let now = snapshot.created;
    log.push("write/read generated snapshot; load older fixtures out of date order".into());
    let newest = store.write_import(snapshot)?;
    ensure!(store.read(&newest)? == *snapshot, "JSON round trip differs");
    let [older, oldest] = copy_older_fixtures(&newest, fixtures)?;
    let entries = store.list()?;
    let expected = [&newest, &older, &oldest];
    ensure!(
        entries.iter().map(|entry| &entry.path).eq(expected),
        "snapshot listing is not newest first"
    );
    let unrelated = newest.with_file_name("snapshot-not-a-date.json");
    fs::write(&session, b"session")?;
    fs::write(&unrelated, b"unrelated")?;
    let limit = random_limit(rng, log);
    store.prune(limit, now)?;
    ensure!(
        store
            .list()?
            .first()
            .is_some_and(|entry| entry.path == newest),
        "prune lost newest snapshot"
    );
    ensure!(
        store.read(&newest)? == *snapshot,
        "prune changed newest snapshot"
    );
    ensure!(fs::read(session)? == b"session", "prune changed session");
    ensure!(
        fs::read(unrelated)? == b"unrelated",
        "prune changed unrelated file"
    );
    Ok(())
}

fn check_snapshot(
    snapshot: &Snapshot,
    fixtures: &[PathBuf; 2],
    rng: &mut Rng,
    log: &mut Vec<String>,
) -> Result<()> {
    log.push("validate generated snapshot".into());
    snapshot.validate()?;
    let selected = random_selection(rng, snapshot);
    let mut keys: Vec<_> = selected.iter().copied().collect();
    keys.sort_unstable();
    log.push(format!("select_tabs({keys:?})"));
    check_selection(snapshot, &selected)?;
    for full_tree in [true, false] {
        log.push(format!("markdown({full_tree})"));
        check_markdown(snapshot, full_tree)?;
    }
    check_store(snapshot, fixtures, rng, log)
}

#[test]
fn random_snapshots_keep_storage_selection_and_export_invariants() {
    let fixtures_dir = tempfile::tempdir().unwrap();
    let fixtures = write_older_fixtures(fixtures_dir.path()).unwrap();
    for seed in 1..=SEEDS {
        let mut rng = Rng::new(seed);
        let snapshot = generate_snapshot(&mut rng);
        let mut log = Vec::new();
        if let Err(problem) = check_snapshot(&snapshot, &fixtures, &mut rng, &mut log) {
            panic!(
                "seed {seed}: {problem:#}\n{}\n{snapshot:#?}",
                log.join("\n")
            );
        }
    }
}
