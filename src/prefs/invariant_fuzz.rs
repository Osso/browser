//! Deterministic preference edits checked against persistence invariants.

use super::*;
use std::collections::HashSet;

const SEEDS: u64 = 320;
const STEPS: usize = 30;
const CONTAINERS: &[&str] = &["work", "personal"];
const SHORTCUTS: &[&str] = &[
    "",
    "Alt+K",
    " alt+k ",
    "Alt+Period",
    "Ctrl+Space",
    "Ctrl+N",
    "Ctrl+Shift+P",
    "Ctrl+Shift+Q",
    "Ctrl+T",
    "Alt+Frog",
    "Shift+Z",
];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, choices: &'a [T]) -> &'a T {
        &choices[self.below(choices.len())]
    }
}

#[derive(Debug)]
enum Operation {
    Set(&'static str, PrefValue),
    Reset(String),
    SavePanelLayout(PanelId, &'static str),
    SaveNavOrder(&'static str),
    ClearPanelContainer(&'static str),
}

impl Operation {
    fn apply(&self, prefs: &mut Prefs) -> Result<(), String> {
        match self {
            Self::Set(key, value) => prefs.set(key, value.clone()),
            Self::Reset(key) => prefs.reset(key),
            Self::SavePanelLayout(id, container) => {
                let mut layout = prefs.panel_layout().clone();
                let mut panel = layout.find(*id).unwrap().clone();
                panel.default_container = Some((*container).into());
                layout.update(panel);
                prefs.save_panel_layout(layout)
            }
            Self::SaveNavOrder(tokens) => prefs.save_nav_order((*tokens).into()),
            Self::ClearPanelContainer(container) => prefs.clear_panel_container(container),
        }
    }
}

struct Fuzz {
    rng: Rng,
    scalar: Vec<&'static PrefEntry>,
}

impl Fuzz {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            scalar: entries()
                .filter(|pref| pref.kind != PrefKind::Shortcut)
                .collect(),
        }
    }

    fn operation(&mut self, prefs: &Prefs) -> Operation {
        match self.rng.below(12) {
            0..=3 => self.scalar_edit(),
            4..=6 => self.shortcut_edit(),
            7 | 8 => self.reset(prefs),
            9 => Operation::SavePanelLayout(self.rng.below(4), self.rng.pick(CONTAINERS)),
            10 => Operation::SaveNavOrder(self.rng.pick(&[
                DEFAULT_NAV_LAYOUT,
                "panel-2 panels settings",
                "panel-1 panel-0 panels search",
                "panels unknown",
            ])),
            _ => Operation::ClearPanelContainer(self.rng.pick(CONTAINERS)),
        }
    }

    fn scalar_edit(&mut self) -> Operation {
        let pref = match self.rng.below(4) {
            0 => find_pref(self.rng.pick(&[
                menu::TAB_LAYOUT,
                menu::PANEL_LAYOUT,
                menu::BOOKMARK_LAYOUT,
                menu::BOOKMARK_PANEL_LAYOUT,
            ]))
            .unwrap(),
            1 => find_pref(self.rng.pick(&PANEL_CONTAINER_PREFS)).unwrap(),
            _ => self.rng.pick(&self.scalar),
        };
        let value = if self.rng.below(5) == 0 {
            pref.default.to_value()
        } else {
            random_value(&mut self.rng, pref)
        };
        Operation::Set(pref.name, value)
    }

    fn shortcut_edit(&mut self) -> Operation {
        // Revisit a few bindings often enough to exercise conflicts and resets.
        let key = if self.rng.below(2) == 0 {
            self.rng.pick(&[
                "shortcuts.next_panel",
                "shortcuts.new_tab_on_panel",
                "shortcuts.fold_branch",
                "shortcuts.expand_branch",
            ])
        } else {
            self.rng.pick(shortcuts::ENTRIES).name
        };
        let chord = self.rng.pick(SHORTCUTS);
        Operation::Set(key, PrefValue::Str((*chord).into()))
    }

    fn reset(&mut self, prefs: &Prefs) -> Operation {
        let keys: Vec<_> = prefs.modified.keys().collect();
        let key = match self.rng.below(4) {
            0 => "unknown.preference",
            1 => self.rng.pick(&self.scalar).name,
            _ if !keys.is_empty() => self.rng.pick(&keys),
            _ => self.rng.pick(shortcuts::ENTRIES).name,
        };
        Operation::Reset(key.into())
    }
}

fn random_value(rng: &mut Rng, pref: &PrefEntry) -> PrefValue {
    match pref.kind {
        PrefKind::Bool => rng
            .pick(&[
                PrefValue::Bool(true),
                PrefValue::Bool(false),
                PrefValue::Int(1),
            ])
            .clone(),
        PrefKind::Int { min, max } => PrefValue::Int(*rng.pick(&[min, max, min - 1, max + 1])),
        PrefKind::Choice(choices) => {
            let choice = rng.below(choices.len() + 1);
            PrefValue::Str(choices.get(choice).unwrap_or(&"invalid-choice").to_string())
        }
        PrefKind::String => random_string_value(rng, pref.name),
        PrefKind::Shortcut => unreachable!(),
    }
}

fn random_string_value(rng: &mut Rng, key: &str) -> PrefValue {
    if rng.below(5) == 0 {
        return PrefValue::Bool(false);
    }
    if let Some(kind) = menu::menu_layout_kind(key) {
        let action = rng.pick(kind.actions);
        let layouts = [
            format!(r#"["{action}","-"]"#),
            format!(r#"["{action}","{action}"]"#),
            r#"["unknown-action"]"#.into(),
            "not JSON".into(),
            "[]".into(),
        ];
        return PrefValue::Str(rng.pick(&layouts).clone());
    }
    let texts = match key {
        NAV_LAYOUT => &[DEFAULT_NAV_LAYOUT, "panel-1 panels settings", "oops"][..],
        menu::IGNORE_CONTAINERS => &["work, /personal/", "/[/", ""][..],
        _ if PANEL_CONTAINER_PREFS.contains(&key) => CONTAINERS,
        _ => &["", "text with \"quotes\"", "two\nlines", "café"][..],
    };
    PrefValue::Str((*rng.pick(texts)).into())
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn compare_prefs(live: &Prefs, other: &Prefs) -> Result<(), String> {
    for entry in entries() {
        let key = entry.name;
        if live.get(key) != other.get(key) {
            return Err(format!(
                "{key}: live {:?}, other {:?}",
                live.get(key),
                other.get(key)
            ));
        }
        if live.is_modified(key) != other.is_modified(key) {
            return Err(format!("{key}: different modified flags"));
        }
    }
    if live.panel_layout() != other.panel_layout() {
        return Err("different panel layouts".into());
    }
    Ok(())
}

fn saved_overrides(prefs: &Prefs, bytes: &Option<Vec<u8>>) -> Result<(), String> {
    let text = std::str::from_utf8(bytes.as_deref().unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let mut actual: toml::Table = text
        .parse()
        .map_err(|error: toml::de::Error| error.to_string())?;
    let saved_layout = actual.remove(PANEL_LAYOUT);
    if saved_layout.is_some() != (prefs.panel_layout() != &PanelLayout::default()) {
        return Err("incorrect presence of saved panel layout".into());
    }
    let mut expected = toml::Table::new();
    for entry in entries() {
        let value = prefs.get(entry.name);
        if value == prefs.default_value(entry.name) {
            continue;
        }
        let raw = match value {
            PrefValue::Bool(value) => toml::Value::Boolean(*value),
            PrefValue::Int(value) => toml::Value::Integer(*value),
            PrefValue::Str(value) => toml::Value::String(value.clone()),
        };
        expected.insert(entry.name.into(), raw);
    }
    if actual != expected {
        return Err(format!(
            "expected flat overrides {expected:?}, got {actual:?}"
        ));
    }
    Ok(())
}

fn unique_shortcuts(prefs: &Prefs) -> Result<(), String> {
    let mut chords = HashSet::new();
    for entry in shortcuts::ENTRIES {
        let chord = prefs.str(entry.name);
        if !chord.is_empty() && !chords.insert(chord) {
            return Err(format!("duplicate loaded shortcut: {chord}"));
        }
    }
    Ok(())
}

fn run_seed(path: &Path, seed: u64, log: &mut Vec<String>) -> Result<(), String> {
    let mut fuzz = Fuzz::new(seed);
    let mut live = Prefs::load(path)?;
    let mut previous = Prefs::load(path)?;
    let mut previous_bytes = read_bytes(path)?;
    for _ in 0..STEPS {
        let operation = fuzz.operation(&live);
        let result = operation.apply(&mut live);
        log.push(format!("{operation:?} -> {result:?}"));
        let bytes = read_bytes(path)?;
        if result.is_err() {
            compare_prefs(&live, &previous)?;
            if bytes != previous_bytes {
                return Err("rejected edit changed file bytes".into());
            }
        }
        let loaded = Prefs::load(path)?;
        compare_prefs(&live, &loaded)?;
        saved_overrides(&live, &bytes)?;
        unique_shortcuts(&loaded)?;
        previous = loaded;
        previous_bytes = bytes;
    }
    Ok(())
}

#[test]
fn random_operation_sequences_preserve_preferences() {
    // Atomic writes fsync on every edit; use Linux's memory-backed filesystem
    // for these logical persistence checks, not a real browser profile.
    let directory = tempfile::tempdir_in("/dev/shm").unwrap();
    for seed in 1..=SEEDS {
        let path = directory.path().join(format!("prefs-{seed}.toml"));
        let mut log = Vec::new();
        if let Err(problem) = run_seed(&path, seed, &mut log) {
            panic!("seed {seed}: {problem}\n{}", log.join("\n"));
        }
    }
}
