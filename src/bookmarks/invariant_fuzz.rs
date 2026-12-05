//! Deterministic random bookmark mutations checked against the store invariants.

use std::path::Path;

use anyhow::{Result, ensure};

use super::{
    BookmarkFolds, BookmarkId, BookmarkViewKey, Bookmarks, DeletedBookmarks, Drop, Kind, ROOTS,
    SavedBookmark, Sort, TabBookmark, TabBookmarkDetails,
};

const SEEDS: u64 = 1024;
const STEPS: usize = 50;
const SNAPSHOT_INTERVAL: usize = 10;

/// Xorshift64, seeded in the same way as the tab tree fuzz test.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn pick(&mut self, ids: &[BookmarkId]) -> BookmarkId {
        ids[self.below(ids.len())]
    }

    fn content(&mut self, kind: Kind) -> (String, Option<String>) {
        let name = ['a', 'b', 'c'][self.below(3)];
        match kind {
            Kind::Bookmark => (format!("page-{name}"), Some(format!("https://{name}.test"))),
            Kind::Folder => (format!("group-{name}"), None),
            Kind::Separator => (String::new(), None),
        }
    }

    fn saved_entries(&mut self) -> Vec<SavedBookmark> {
        let grouped = self.coin();
        let (title, url) = self.content(Kind::Folder);
        let mut tabs = vec![TabBookmark {
            id: 1,
            parent: None,
            title,
            url,
            details: None,
        }];
        for id in 2..=2 + self.below(2) as u64 {
            let (title, url) = self.content(Kind::Bookmark);
            tabs.push(TabBookmark {
                id,
                parent: grouped.then_some(1),
                title,
                url,
                details: Some(TabBookmarkDetails {
                    pinned: self.coin(),
                    ..Default::default()
                }),
            });
        }
        let mut entries = SavedBookmark::from_tabs(&tabs, grouped);
        if self.below(8) == 0 {
            entries.push(SavedBookmark::link("bad".into(), "invalid URL".into()));
        }
        entries
    }
}

#[derive(Debug)]
enum Operation {
    Insert(BookmarkId, Kind, String, Option<String>, i64),
    InsertSaved(BookmarkId, Vec<SavedBookmark>, i64),
    InsertSavedAt(Drop, Vec<SavedBookmark>, i64),
    Edit(BookmarkId, String, Option<String>),
    Move(BookmarkId, Drop),
    MoveSelected(Vec<BookmarkId>, Drop),
    CopySelected(Vec<BookmarkId>, Drop),
    Delete(BookmarkId),
    DeleteSelected(Vec<BookmarkId>),
    Undo,
    Sort(Vec<BookmarkId>, Sort, bool, bool),
    Refresh(BookmarkId, Vec<SavedBookmark>, i64),
    ToggleFold(BookmarkId),
}

impl Operation {
    fn allows_partial_failure(&self) -> bool {
        // operations.rs tests preserve rows preceding an invalid saved entry
        // or a duplicate ID encountered partway through Undo.
        matches!(
            self,
            Self::InsertSaved(..) | Self::InsertSavedAt(..) | Self::Refresh(..) | Self::Undo
        )
    }

    fn apply(self, tree: &mut Bookmarks, undo: &mut Vec<DeletedBookmarks>) -> Result<()> {
        match self {
            Self::Insert(parent, kind, title, url, added) => {
                tree.insert(parent, kind, title, url, added).map(|_| ())
            }
            Self::InsertSaved(parent, entries, added) => tree.insert_saved(parent, &entries, added),
            Self::InsertSavedAt(drop, entries, added) => {
                tree.insert_saved_at(drop, &entries, added)
            }
            Self::Edit(id, title, url) => tree.edit(id, title, url),
            Self::Move(id, drop) => tree.move_to(id, drop),
            Self::MoveSelected(ids, drop) => tree.move_selected(&ids, drop),
            Self::CopySelected(ids, drop) => tree.copy_selected(&ids, drop),
            Self::Delete(id) => tree.delete(id),
            Self::DeleteSelected(ids) => {
                undo.push(tree.delete_selected(&ids)?);
                Ok(())
            }
            Self::Undo => restore_latest(tree, undo),
            Self::Sort(ids, sort, descending, expanded) => {
                tree.sort_selected(&ids, |_| expanded, sort, descending)
            }
            Self::Refresh(parent, entries, added) => {
                tree.refresh_saved(parent, &entries, added).map(|_| ())
            }
            Self::ToggleFold(id) => {
                toggle_fold(tree, id);
                Ok(())
            }
        }
    }
}

fn restore_latest(tree: &mut Bookmarks, undo: &mut Vec<DeletedBookmarks>) -> Result<()> {
    match undo.pop() {
        Some(deleted) => tree.restore_deleted(&deleted),
        None => Ok(()),
    }
}

fn toggle_fold(tree: &mut Bookmarks, id: BookmarkId) {
    let key = BookmarkViewKey::All;
    let mut folds = tree
        .folds(key)
        .cloned()
        .unwrap_or_else(|| BookmarkFolds::default_for_root(None));
    folds.toggle(id);
    tree.set_folds(key, folds);
}

struct Fuzz {
    tree: Bookmarks,
    rng: Rng,
    undo: Vec<DeletedBookmarks>,
    log: Vec<String>,
}

impl Fuzz {
    fn new(seed: u64) -> Self {
        Self {
            tree: Bookmarks::default(),
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            undo: Vec::new(),
            log: Vec::new(),
        }
    }

    fn pick_id(&mut self) -> BookmarkId {
        // Mostly choose a real nonroot, but also exercise root and missing-ID errors.
        let root_count = ROOTS.len();
        let nonroots = self.tree.nodes.len() - root_count;
        match self.rng.below(8) {
            0 => self.tree.next_id,
            1 => ROOTS[self.rng.below(root_count)].0,
            _ if nonroots > 0 => self.tree.nodes[root_count + self.rng.below(nonroots)].id,
            _ => ROOTS[self.rng.below(root_count)].0,
        }
    }

    fn folder(&mut self) -> BookmarkId {
        let folders: Vec<_> = self
            .tree
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Folder)
            .map(|node| node.id)
            .collect();
        self.rng.pick(&folders)
    }

    fn destination(&mut self) -> BookmarkId {
        if self.rng.below(8) == 0 {
            self.pick_id()
        } else {
            self.folder()
        }
    }

    fn drop_target(&mut self) -> Drop {
        match self.rng.below(3) {
            0 => Drop::Before(self.pick_id()),
            1 => Drop::After(self.pick_id()),
            _ => Drop::Inside(self.destination()),
        }
    }

    fn selection(&mut self) -> Vec<BookmarkId> {
        (0..1 + self.rng.below(3)).map(|_| self.pick_id()).collect()
    }

    fn insert(&mut self, added: i64) -> Operation {
        let parent = self.destination();
        let kind = [Kind::Bookmark, Kind::Folder, Kind::Separator][self.rng.below(3)];
        let (title, url) = self.rng.content(kind);
        Operation::Insert(parent, kind, title, url, added)
    }

    fn edit(&mut self) -> Operation {
        let id = self.pick_id();
        let kind = self.tree.node(id).map_or(Kind::Bookmark, |node| node.kind);
        let (title, mut url) = self.rng.content(kind);
        if self.rng.below(4) == 0 {
            url = Some("invalid URL".into());
        }
        Operation::Edit(id, title, url)
    }

    fn operation(&mut self, added: i64) -> Operation {
        match self.rng.below(16) {
            0..=3 => self.insert(added),
            4 => Operation::InsertSaved(self.destination(), self.rng.saved_entries(), added),
            5 => Operation::InsertSavedAt(self.drop_target(), self.rng.saved_entries(), added),
            6 => self.edit(),
            7 => Operation::Move(self.pick_id(), self.drop_target()),
            8 => Operation::MoveSelected(self.selection(), self.drop_target()),
            9 => Operation::CopySelected(self.selection(), self.drop_target()),
            10 => Operation::Delete(self.pick_id()),
            11 => Operation::DeleteSelected(self.selection()),
            12 => Operation::Undo,
            13 => Operation::Sort(
                self.selection(),
                [Sort::Title, Sort::Url, Sort::Added][self.rng.below(3)],
                self.rng.coin(),
                self.rng.coin(),
            ),
            14 => Operation::Refresh(self.destination(), self.rng.saved_entries(), added),
            _ => Operation::ToggleFold(self.folder()),
        }
    }

    fn step(&mut self, step: usize) -> Result<()> {
        let operation = self.operation(step as i64);
        let before = self.tree.clone();
        let partial = operation.allows_partial_failure();
        self.log.push(format!("{step}: {operation:?}"));
        let result = operation.apply(&mut self.tree, &mut self.undo);
        if let Err(error) = &result {
            self.log.push(format!("    rejected: {error:#}"));
        }
        self.tree.validate()?;
        for (id, _) in ROOTS {
            ensure!(
                self.tree.node(id) == before.node(id),
                "fixed root {id} changed"
            );
        }
        if result.is_err() && !partial {
            ensure!(
                snapshot(&self.tree)? == snapshot(&before)?,
                "failed operation changed the tree: {result:?}"
            );
        }
        Ok(())
    }
}

fn snapshot(tree: &Bookmarks) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(tree)?)
}

fn check_round_trip(tree: &Bookmarks, path: &Path) -> Result<()> {
    tree.save(path)?;
    let loaded = Bookmarks::load(path)?;
    ensure!(
        snapshot(&loaded)? == snapshot(tree)?,
        "snapshot changed after save/load"
    );
    Ok(())
}

#[test]
fn random_operation_sequences_keep_bookmark_invariants() {
    // Use tmpfs for the snapshots: thousands of fsyncs on a disk would dominate runtime.
    let dir = tempfile::tempdir_in("/dev/shm").unwrap();
    let path = dir.path().join("bookmarks.json");
    for seed in 1..=SEEDS {
        let mut fuzz = Fuzz::new(seed);
        for step in 1..=STEPS {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                fuzz.step(step)?;
                if step % SNAPSHOT_INTERVAL == 0 {
                    check_round_trip(&fuzz.tree, &path)?;
                }
                Ok::<_, anyhow::Error>(())
            }));
            match result {
                Ok(Ok(())) => (),
                Ok(Err(error)) => panic!("seed {seed}: {error:#}\n{}", fuzz.log.join("\n")),
                Err(panic) => {
                    eprintln!("seed {seed}: operation panicked\n{}", fuzz.log.join("\n"));
                    std::panic::resume_unwind(panic);
                }
            }
        }
    }
}
