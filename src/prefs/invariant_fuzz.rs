//! Deterministic preference edits checked against persistence invariants.

use super::*;
use std::collections::HashSet;

const SEEDS: u64 = 320;
const STEPS: usize = 30;
#[cfg(all(feature = "panels", feature = "containers"))]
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
    #[cfg(all(feature = "panels", feature = "containers"))]
    SavePanelLayout(PanelId, &'static str),
    #[cfg(feature = "panels")]
    SaveNavOrder(&'static str),
    #[cfg(all(feature = "panels", feature = "containers"))]
    ClearPanelContainer(&'static str),
}

impl Operation {
    fn apply(&self, prefs: &mut Prefs) -> Result<(), String> {
        match self {
            Self::Set(key, value) => prefs.set(key, value.clone()),
            Self::Reset(key) => prefs.reset(key),
            #[cfg(all(feature = "panels", feature = "containers"))]
            Self::SavePanelLayout(id, container) => {
                let mut layout = prefs.panel_layout().clone();
                let mut panel = layout.find(*id).unwrap().clone();
                panel.default_container = Some((*container).into());
                layout.update(panel);
                prefs.save_panel_layout(layout)
            }
            #[cfg(feature = "panels")]
            Self::SaveNavOrder(tokens) => prefs.save_nav_order((*tokens).into()),
            #[cfg(all(feature = "panels", feature = "containers"))]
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
            #[cfg(all(feature = "panels", feature = "containers"))]
            9 => Operation::SavePanelLayout(self.rng.below(4), self.rng.pick(CONTAINERS)),
            #[cfg(feature = "panels")]
            10 => Operation::SaveNavOrder(self.rng.pick(&[
                DEFAULT_NAV_LAYOUT,
                "panel-2 panels settings",
                "panel-1 panel-0 panels search",
                "panels unknown",
            ])),
            #[cfg(all(feature = "panels", feature = "containers"))]
            _ => Operation::ClearPanelContainer(self.rng.pick(CONTAINERS)),
            #[cfg(not(all(feature = "panels", feature = "containers")))]
            _ => self.scalar_edit(),
        }
    }

    fn scalar_edit(&mut self) -> Operation {
        let pref = match self.rng.below(4) {
            0 => find_pref(self.rng.pick(&[
                menu::TAB_LAYOUT,
                #[cfg(feature = "panels")]
                menu::PANEL_LAYOUT,
                #[cfg(feature = "bookmarks")]
                menu::BOOKMARK_LAYOUT,
                #[cfg(feature = "bookmarks")]
                menu::BOOKMARK_PANEL_LAYOUT,
            ]))
            .unwrap(),
            #[cfg(all(feature = "panels", feature = "containers"))]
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
                #[cfg(feature = "panels")]
                "shortcuts.next_panel",
                #[cfg(feature = "panels")]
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
        PrefKind::Int { min, max } => {
            PrefValue::Int(*rng.pick(&[min, max, min.saturating_sub(1), max.saturating_add(1)]))
        }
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
        #[cfg(feature = "panels")]
        NAV_LAYOUT => &[DEFAULT_NAV_LAYOUT, "panel-1 panels settings", "oops"][..],
        #[cfg(feature = "containers")]
        menu::IGNORE_CONTAINERS => &["work, /personal/", "/[/", ""][..],
        #[cfg(all(feature = "panels", feature = "containers"))]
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

fn compare_prefs(live: &Prefs, loaded: &Prefs) -> Result<(), String> {
    for entry in entries() {
        let key = entry.name;
        let live_value = live.get(key);
        let loaded_value = loaded.get(key);
        if live_value != loaded_value {
            return Err(format!(
                "{key}: live {live_value:?}, reloaded {loaded_value:?}"
            ));
        }
        if live.is_modified(key) != loaded.is_modified(key) {
            return Err(format!("{key}: different modified flags"));
        }
    }
    if live.panel_layout() != loaded.panel_layout() {
        return Err("different panel layouts".into());
    }
    Ok(())
}

fn saved_overrides(prefs: &Prefs, bytes: Option<&[u8]>) -> Result<(), String> {
    let text = std::str::from_utf8(bytes.unwrap_or_default()).map_err(|error| error.to_string())?;
    let mut actual: toml::Table = text
        .parse()
        .map_err(|error: toml::de::Error| error.to_string())?;
    let saved_layout = actual.remove(PANEL_LAYOUT);
    if saved_layout.is_some() != (prefs.panel_layout() != &PanelLayout::default()) {
        return Err("incorrect presence of saved panel layout".into());
    }
    let mut expected = toml::Table::new();
    for (key, value) in &prefs.modified {
        if value == prefs.default_value(key) {
            return Err(format!("default value marked modified: {key}"));
        }
        let raw = match value {
            PrefValue::Bool(value) => toml::Value::Boolean(*value),
            PrefValue::Int(value) => toml::Value::Integer(*value),
            PrefValue::Str(value) => toml::Value::String(value.clone()),
        };
        expected.insert(key.clone(), raw);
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

// A directory at the destination forces atomic replacement to fail even when
// tests run as root. Move the previous file aside and restore it afterward.
fn apply_blocked(operation: &Operation, prefs: &mut Prefs, path: &Path) -> Result<(), String> {
    let backup = path.with_extension("previous");
    let existed = path.exists();
    if existed {
        fs::rename(path, &backup).unwrap();
    }
    fs::create_dir(path).unwrap();
    let result = operation.apply(prefs);
    fs::remove_dir(path).unwrap();
    if existed {
        fs::rename(backup, path).unwrap();
    }
    result
}

fn run_seed(path: &Path, seed: u64, log: &mut Vec<String>) -> Result<(), String> {
    let mut fuzz = Fuzz::new(seed);
    let mut live = Prefs::load(path)?;
    let mut previous_bytes = read_bytes(path)?;
    for step in 0..STEPS {
        let operation = fuzz.operation(&live);
        let blocked =
            step % 7 == 0 && matches!(operation, Operation::Set(..) | Operation::Reset(..));
        let result = if blocked {
            apply_blocked(&operation, &mut live, path)
        } else {
            operation.apply(&mut live)
        };
        log.push(format!("{operation:?} (blocked={blocked}) -> {result:?}"));
        if blocked && result.is_ok() {
            return Err("edit succeeded with a blocked file destination".into());
        }
        let bytes = read_bytes(path)?;
        if result.is_err() && bytes != previous_bytes {
            return Err("rejected edit changed file bytes".into());
        }
        // After an error, unchanged bytes plus equality with the reload also
        // prove the live preferences did not change since the preceding step.
        let loaded = Prefs::load(path)?;
        compare_prefs(&live, &loaded)?;
        saved_overrides(&live, bytes.as_deref())?;
        unique_shortcuts(&loaded)?;
        previous_bytes = bytes;
    }
    Ok(())
}

fn run_seeds(root: &Path, seeds: std::ops::RangeInclusive<u64>) {
    for seed in seeds {
        let path = root.join(format!("prefs-{seed}.toml"));
        let mut log = Vec::new();
        if let Err(problem) = run_seed(&path, seed, &mut log) {
            panic!("seed {seed}: {problem}\n{}", log.join("\n"));
        }
    }
}

#[test]
fn random_operation_sequences_preserve_preferences() {
    // Atomic writes fsync on every edit; use Linux's memory-backed filesystem
    // for these logical persistence checks, not a real browser profile.
    let directory = tempfile::tempdir_in("/dev/shm").unwrap();
    // Independent files let the exhaustive per-key comparison run concurrently.
    const WORKERS: u64 = 8;
    std::thread::scope(|scope| {
        for worker in 0..WORKERS {
            let root = directory.path();
            let first = worker * SEEDS / WORKERS + 1;
            let last = (worker + 1) * SEEDS / WORKERS;
            scope.spawn(move || run_seeds(root, first..=last));
        }
    });
}
