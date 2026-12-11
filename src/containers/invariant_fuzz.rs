//! Deterministic operation sequences over the persisted container configuration.

use std::collections::HashSet;
use std::path::Path;

use super::{Container, ContainerColor, ContainerId, Containers};

const SEEDS: u64 = 1000;
const STEPS: usize = 40;
const CHECKPOINT_INTERVAL: usize = 5;
const WORKERS: u64 = 8;

const HOSTS: &[&str] = &[
    "example.org",
    "EXAMPLE.ORG.",
    "docs.example.org",
    "DOCS.EXAMPLE.ORG.",
    "deep.docs.example.org",
    "bücher.example",
    "xn--bcher-kva.example",
    "shop.bücher.example.",
    "127.0.0.1",
    "[2001:db8::42]",
    "other.example",
    "example.org/path",
    "",
    "..example.org",
];
const COLORS: &[ContainerColor] = &[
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
const PROXIES: &[Option<&str>] = &[
    None,
    None,
    Some("http://127.0.0.1:8080"),
    Some("https://proxy.example"),
    Some("socks5://fixture:p%40ss@proxy.example:1080"),
    Some("socks5h://fixture:p%3Ass@[2001:db8::42]:1080"),
    Some("socks5://proxy.example"),
    Some("http://proxy.example/path"),
    Some("ftp://proxy.example:21"),
    Some("malformed"),
];

// Candidate sites are in descending specificity, independent of the matching code.
const ROUTES: &[(&str, &[&str])] = &[
    ("https://EXAMPLE.ORG./", &["example.org"]),
    (
        "http://docs.example.org:8000/x",
        &["docs.example.org", "example.org"],
    ),
    (
        "https://deep.docs.example.org/",
        &["deep.docs.example.org", "docs.example.org", "example.org"],
    ),
    (
        "https://www.deep.docs.example.org./",
        &["deep.docs.example.org", "docs.example.org", "example.org"],
    ),
    ("https://bücher.example/", &["xn--bcher-kva.example"]),
    (
        "https://www.shop.xn--bcher-kva.example/",
        &["shop.xn--bcher-kva.example", "xn--bcher-kva.example"],
    ),
    ("http://127.0.0.1:8000/", &["127.0.0.1"]),
    ("http://[2001:db8::42]:8000/", &["[2001:db8::42]"]),
    ("https://other.example/", &["other.example"]),
    ("https://notexample.org/", &[]),
    ("https://example.org.other.example/", &["other.example"]),
    ("https://example.org../", &[]),
    ("https://example.org@unassigned.example/", &[]),
    ("file:///example.org", &[]),
    ("not a URL", &[]),
];

/// Xorshift64; deterministic so a failing seed can be replayed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.below(values.len())]
    }
}

#[derive(Debug)]
enum Operation {
    Edit(Container),
    Remove(ContainerId),
    Site(&'static str, Option<ContainerId>),
    ParseCurrent,
    ParseInvalid(&'static str),
    RestoreCheckpoint,
}

struct Fuzz {
    config: Containers,
    rng: Rng,
    generated: HashSet<ContainerId>,
}

impl Fuzz {
    fn new(seed: u64, path: &Path) -> Result<Self, String> {
        Ok(Self {
            config: Containers::load_or_create(path)?,
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            generated: HashSet::new(),
        })
    }

    fn pick_id(&mut self) -> ContainerId {
        let entries = self.config.entries();
        let index = self.rng.below(entries.len() + 1);
        entries
            .get(index)
            .map_or_else(|| "missing".into(), |entry| entry.id.clone())
    }

    fn random_draft(&mut self) -> Container {
        let id = self.pick_id();
        let mut draft = self
            .config
            .find(&id)
            .cloned()
            .unwrap_or_else(Container::draft);
        draft.name = self
            .rng
            .pick(&["Personal", "Research", "Équipe", "", "  ", "Work"])
            .to_string();
        draft.color = *self.rng.pick(COLORS);
        draft.icon = self
            .rng
            .pick(&["fingerprint", "briefcase", "", "unknown-icon", "日本語"])
            .to_string();
        draft.proxy = self.rng.pick(PROXIES).map(str::to_owned);
        if self.rng.below(4) == 0 {
            draft.sites = vec![self.rng.pick(HOSTS).to_string()];
        }
        draft
    }

    fn next_operation(&mut self) -> Operation {
        match self.rng.below(12) {
            0..=3 => Operation::Edit(self.random_draft()),
            4 => Operation::Remove(self.pick_id()),
            5..=7 => Operation::Site(self.rng.pick(HOSTS), Some(self.pick_id())),
            8 => Operation::Site(self.rng.pick(HOSTS), None),
            9 => Operation::ParseCurrent,
            10 => Operation::ParseInvalid(self.rng.pick(&[
                "color = 'invisible'\nicon = 'fingerprint'",
                "color = 'blue'\nicon = 42",
                "color = 'blue'\nicon = 'fingerprint'\nsites = ['example.org', 'EXAMPLE.ORG.']",
            ])),
            _ => Operation::RestoreCheckpoint,
        }
    }

    fn edit(&mut self, draft: Container) -> Result<(), String> {
        let before = self.config.clone();
        let existing = before.find(&draft.id).is_some();
        let id = match self.config.edit(draft.clone()) {
            Ok(id) => id,
            Err(_) => return check_unchanged(&before, &self.config),
        };
        if existing && id != draft.id {
            return Err(format!("edit replaced {} with {id}", draft.id));
        }
        if !existing && !self.generated.insert(id.clone()) {
            return Err(format!("generated ID reused: {id}"));
        }
        if self.config.find(&id).is_none() {
            return Err(format!("successful edit did not create or update {id}"));
        }
        Ok(())
    }

    fn set_site(&mut self, host: &str, id: Option<&str>) -> Result<(), String> {
        let before = self.config.clone();
        match self.config.set_site(host, id) {
            Ok(()) => Ok(()),
            Err(_) => check_unchanged(&before, &self.config),
        }
    }

    fn apply(&mut self, operation: Operation, path: &Path) -> Result<(), String> {
        match operation {
            Operation::Edit(draft) => self.edit(draft)?,
            Operation::Remove(id) => {
                let before = self.config.clone();
                if self.config.remove(&id).is_err() {
                    check_unchanged(&before, &self.config)?;
                }
            }
            Operation::Site(host, id) => self.set_site(host, id.as_deref())?,
            Operation::ParseCurrent => self.config = parse_round_trip(&self.config)?,
            Operation::ParseInvalid(fields) => reject_invalid_parse(fields)?,
            Operation::RestoreCheckpoint => {
                let mut restored = Containers::load_or_create(path)?;
                restored.preserve_generated_ids(&self.config);
                self.config = restored;
            }
        }
        let mut validated = self.config.clone();
        validated.validate()?;
        check_routes(&self.config)
    }
}

fn serialize(config: &Containers) -> Result<String, String> {
    toml::to_string(config).map_err(|error| error.to_string())
}

fn check_unchanged(before: &Containers, after: &Containers) -> Result<(), String> {
    if serialize(before)? != serialize(after)? {
        return Err("rejected operation changed the serialized configuration".into());
    }
    Ok(())
}

fn parse_round_trip(config: &Containers) -> Result<Containers, String> {
    let parsed = Containers::parse(&serialize(config)?)?;
    if &parsed != config {
        return Err("parse changed the configuration".into());
    }
    Ok(parsed)
}

fn reject_invalid_parse(fields: &str) -> Result<(), String> {
    let text = format!("[[container]]\nid = 'fixture'\nname = 'Fixture'\n{fields}");
    if Containers::parse(&text).is_ok() {
        return Err(format!("accepted invalid configuration: {text}"));
    }
    Ok(())
}

fn check_routes(config: &Containers) -> Result<(), String> {
    for (uri, candidates) in ROUTES {
        let expected = candidates.iter().find_map(|site| {
            config
                .entries()
                .iter()
                .find(|entry| entry.sites.iter().any(|rule| rule == site))
        });
        let expected = expected.map(|entry| &entry.id);
        let actual = config.assigned(uri);
        if actual != expected {
            return Err(format!(
                "assigned({uri:?}) = {actual:?}, expected {expected:?}"
            ));
        }
    }
    Ok(())
}

fn checkpoint(config: &Containers, path: &Path) -> Result<(), String> {
    config.save(path)?;
    let loaded = Containers::load_or_create(path)?;
    if loaded != *config {
        return Err("save/load changed the configuration".into());
    }
    Ok(())
}

fn run_seed(seed: u64) {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("seed {seed}: {error}"));
    let path = directory.path().join("containers.toml");
    let mut fuzz = Fuzz::new(seed, &path).unwrap_or_else(|error| panic!("seed {seed}: {error}"));
    let mut log = Vec::new();
    for step in 1..=STEPS {
        let operation = fuzz.next_operation();
        log.push(format!("{step}: {operation:?}"));
        if let Err(problem) = fuzz.apply(operation, &path) {
            panic!("seed {seed}: {problem}\n{}", log.join("\n"));
        }
        if step % CHECKPOINT_INTERVAL == 0 {
            log.push("save/load".into());
            if let Err(problem) = checkpoint(&fuzz.config, &path) {
                panic!("seed {seed}: {problem}\n{}", log.join("\n"));
            }
        }
    }
}

#[test]
fn random_operations_preserve_container_invariants() {
    std::thread::scope(|scope| {
        for worker in 0..WORKERS {
            scope.spawn(move || {
                for seed in (worker + 1..=SEEDS).step_by(WORKERS as usize) {
                    run_seed(seed);
                }
            });
        }
    });
}
