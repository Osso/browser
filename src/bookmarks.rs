//! The bookmark tree and its on-disk snapshot.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

#[path = "bookmarks/operations.rs"]
mod operations;
pub use operations::{DeletedBookmarks, SavedBookmark, TabBookmark};

pub type BookmarkId = u64;
pub const TOOLBAR: BookmarkId = 1;
pub const MENU: BookmarkId = 2;
pub const OTHER: BookmarkId = 3;
pub const ROOTS: [(BookmarkId, &str); 3] = [
    (TOOLBAR, "Bookmarks Toolbar"),
    (MENU, "Bookmarks Menu"),
    (OTHER, "Other Bookmarks"),
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Bookmark,
    Folder,
    Separator,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Node {
    pub id: BookmarkId,
    pub kind: Kind,
    pub title: String,
    pub url: Option<String>,
    pub parent: Option<BookmarkId>,
    pub index: usize,
    /// Microseconds since the Unix epoch, as in Firefox Places.
    pub added: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Title,
    Url,
    Added,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    Before(BookmarkId),
    Inside(BookmarkId),
    After(BookmarkId),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Bookmarks {
    next_id: BookmarkId,
    nodes: Vec<Node>,
}

impl Default for Bookmarks {
    fn default() -> Self {
        let nodes = ROOTS
            .iter()
            .enumerate()
            .map(|(index, &(id, title))| Node {
                id,
                kind: Kind::Folder,
                title: title.into(),
                url: None,
                parent: None,
                index,
                added: 0,
            })
            .collect();
        Self {
            next_id: OTHER + 1,
            nodes,
        }
    }
}

impl Bookmarks {
    pub fn default_path() -> Result<PathBuf> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let base = match data {
            Some(path) => path,
            None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?)
                .join(".local/share"),
        };
        Ok(base.join("browser/bookmarks.json"))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
        };
        let tree: Self =
            serde_json::from_slice(&data).with_context(|| format!("decode {}", path.display()))?;
        tree.validate()
            .with_context(|| format!("validate {}", path.display()))?;
        Ok(tree)
    }

    /// Replace the snapshot only after the complete new file is on disk.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.write_snapshot(path, |from, to| fs::rename(from, to))
    }

    /// Install an initial snapshot, without replacing any existing bookmarks.
    pub fn save_new(&self, path: &Path) -> Result<()> {
        self.write_snapshot(path, |from, to| fs::hard_link(from, to))
    }

    fn write_snapshot(
        &self,
        path: &Path,
        install: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        let folder = path
            .parent()
            .context("bookmark store has no parent directory")?;
        fs::create_dir_all(folder).with_context(|| format!("create {}", folder.display()))?;
        let (temp, file) = create_snapshot_temp(folder)?;
        let result = flush_snapshot(file, &bytes).and_then(|()| install(&temp, path));
        remove_snapshot_temp(&temp);
        result.with_context(|| format!("write {}", path.display()))
    }

    pub fn node(&self, id: BookmarkId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn children(&self, parent: BookmarkId) -> Vec<&Node> {
        let mut children: Vec<_> = self
            .nodes
            .iter()
            .filter(|node| node.parent == Some(parent))
            .collect();
        children.sort_by_key(|node| node.index);
        children
    }

    pub fn child_lists(&self) -> HashMap<BookmarkId, Vec<&Node>> {
        let mut lists: HashMap<_, Vec<_>> = HashMap::new();
        for node in &self.nodes {
            if let Some(parent) = node.parent {
                lists.entry(parent).or_default().push(node);
            }
        }
        for list in lists.values_mut() {
            list.sort_by_key(|node| node.index);
        }
        lists
    }

    pub fn contains_url(&self, url: &str) -> bool {
        self.find_url(url).is_some()
    }

    pub fn find_url(&self, url: &str) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|node| node.url.as_deref() == Some(url))
    }

    pub fn insert(
        &mut self,
        parent: BookmarkId,
        kind: Kind,
        title: String,
        url: Option<String>,
        added: i64,
    ) -> Result<BookmarkId> {
        ensure!(
            self.is_folder(parent),
            "destination is not a bookmark folder"
        );
        validate_content(kind, &title, url.as_deref())?;
        let id = self.next_id;
        self.next_id = id.checked_add(1).context("bookmark IDs exhausted")?;
        let index = self
            .nodes
            .iter()
            .filter(|node| node.parent == Some(parent))
            .count();
        self.nodes.push(Node {
            id,
            kind,
            title,
            url,
            parent: Some(parent),
            index,
            added,
        });
        Ok(id)
    }

    pub fn edit(&mut self, id: BookmarkId, title: String, url: Option<String>) -> Result<()> {
        let node = self
            .nodes
            .iter_mut()
            .find(|node| node.id == id)
            .context("bookmark no longer exists")?;
        ensure!(node.parent.is_some(), "cannot edit a bookmark root");
        validate_content(node.kind, &title, url.as_deref())?;
        node.title = title;
        node.url = url;
        Ok(())
    }

    pub fn delete(&mut self, id: BookmarkId) -> Result<()> {
        let parent = self.parent(id)?;
        let mut removed = HashSet::new();
        self.collect_branch(id, &mut removed);
        self.nodes.retain(|node| !removed.contains(&node.id));
        let order = self.child_ids_without(parent, id);
        self.set_order(parent, &order);
        Ok(())
    }

    pub fn move_to(&mut self, id: BookmarkId, target: Drop) -> Result<()> {
        let from = self.parent(id)?;
        let (parent, order) = self.drop_order(id, target)?;
        if let Some(node) = self.nodes.iter_mut().find(|node| node.id == id) {
            node.parent = Some(parent);
        }
        self.set_order(parent, &order);
        if from != parent {
            let order = self.child_ids_without(from, id);
            self.set_order(from, &order);
        }
        Ok(())
    }

    pub fn can_drop(&self, id: BookmarkId, target: Drop) -> bool {
        self.parent(id).is_ok() && self.drop_parent(id, target).is_ok()
    }

    pub fn sort(&mut self, parent: BookmarkId, by: Sort, descending: bool) {
        let mut children = self.children(parent);
        // Keep separators in place and sort each group between them.
        for section in children.split_mut(|node| node.kind == Kind::Separator) {
            section.sort_by(|a, b| sort_nodes(a, b, by, descending));
        }
        let order: Vec<_> = children.iter().map(|node| node.id).collect();
        self.set_order(parent, &order);
    }

    fn parent(&self, id: BookmarkId) -> Result<BookmarkId> {
        self.node(id)
            .and_then(|node| node.parent)
            .context("bookmark is missing or is a root")
    }

    fn is_folder(&self, id: BookmarkId) -> bool {
        self.node(id).is_some_and(|node| node.kind == Kind::Folder)
    }

    fn drop_parent(&self, id: BookmarkId, target: Drop) -> Result<BookmarkId> {
        let (anchor, parent) = match target {
            Drop::Inside(anchor) => (anchor, anchor),
            Drop::Before(anchor) | Drop::After(anchor) => (anchor, self.parent(anchor)?),
        };
        ensure!(id != anchor, "cannot drop a bookmark on itself");
        ensure!(
            self.is_folder(parent),
            "destination is not a bookmark folder"
        );
        ensure!(
            !self.ancestors_include(parent, id),
            "cannot move a folder into its own branch"
        );
        Ok(parent)
    }

    fn drop_order(&self, id: BookmarkId, target: Drop) -> Result<(BookmarkId, Vec<BookmarkId>)> {
        let parent = self.drop_parent(id, target)?;
        let mut order = self.child_ids_without(parent, id);
        let (anchor, offset) = match target {
            Drop::Inside(_) => {
                order.push(id);
                return Ok((parent, order));
            }
            Drop::Before(anchor) => (anchor, 0),
            Drop::After(anchor) => (anchor, 1),
        };
        let index = order
            .iter()
            .position(|&sibling| sibling == anchor)
            .context("bookmark drop target is missing")?;
        order.insert(index + offset, id);
        Ok((parent, order))
    }

    fn child_ids_without(&self, parent: BookmarkId, excluded: BookmarkId) -> Vec<BookmarkId> {
        self.children(parent)
            .into_iter()
            .map(|node| node.id)
            .filter(|&id| id != excluded)
            .collect()
    }

    fn set_order(&mut self, parent: BookmarkId, order: &[BookmarkId]) {
        let indices: HashMap<_, _> = order.iter().zip(0..).collect();
        for node in self
            .nodes
            .iter_mut()
            .filter(|node| node.parent == Some(parent))
        {
            node.index = indices[&node.id];
        }
    }

    fn collect_branch(&self, id: BookmarkId, removed: &mut HashSet<BookmarkId>) {
        removed.insert(id);
        for child in self.children(id) {
            self.collect_branch(child.id, removed);
        }
    }

    fn ancestors_include(&self, start: BookmarkId, needle: BookmarkId) -> bool {
        let mut current = Some(start);
        while let Some(id) = current {
            if id == needle {
                return true;
            }
            current = self.node(id).and_then(|node| node.parent);
        }
        false
    }

    fn validate(&self) -> Result<()> {
        let ids: HashSet<_> = self.nodes.iter().map(|node| node.id).collect();
        ensure!(!ids.contains(&0), "invalid bookmark ID");
        ensure!(ids.len() == self.nodes.len(), "duplicate bookmark ID");
        ensure!(
            ids.iter().all(|&id| id < self.next_id),
            "invalid next bookmark ID"
        );
        let roots = Self::default();
        for root in &roots.nodes {
            ensure!(self.node(root.id) == Some(root), "invalid bookmark root");
        }
        for node in self.nodes.iter().filter(|node| node.id > OTHER) {
            self.validate_child(node)?;
        }
        for (parent, children) in self.child_lists() {
            let contiguous = children
                .iter()
                .enumerate()
                .all(|(index, node)| node.index == index);
            ensure!(
                contiguous,
                "invalid child order in bookmark folder {parent}"
            );
        }
        Ok(())
    }

    fn validate_child(&self, node: &Node) -> Result<()> {
        validate_content(node.kind, &node.title, node.url.as_deref())?;
        let mut seen = HashSet::from([node.id]);
        let mut id = node.id;
        while id > OTHER {
            let parent = self.parent(id)?;
            ensure!(self.is_folder(parent), "bookmark parent is not a folder");
            ensure!(seen.insert(parent), "cyclic bookmark ancestry");
            id = parent;
        }
        Ok(())
    }
}

fn validate_content(kind: Kind, title: &str, url: Option<&str>) -> Result<()> {
    match (kind, url) {
        (Kind::Bookmark, Some(url)) => {
            url::Url::parse(url).context("enter a complete URL")?;
        }
        (Kind::Folder, None) => ensure!(!title.trim().is_empty(), "enter a folder title"),
        (Kind::Separator, None) => ensure!(title.is_empty(), "separators cannot have titles"),
        _ => anyhow::bail!("URL does not match bookmark type"),
    }
    Ok(())
}

fn sort_nodes(a: &Node, b: &Node, by: Sort, descending: bool) -> Ordering {
    let order = match by {
        Sort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        Sort::Url => a.url.cmp(&b.url),
        Sort::Added => a.added.cmp(&b.added),
    };
    if descending { order.reverse() } else { order }
}

fn create_snapshot_temp(folder: &Path) -> Result<(PathBuf, File)> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    loop {
        let sequence = NEXT_TEMP.fetch_add(1, Relaxed);
        let path = folder.join(format!(".bookmarks-{pid}-{sequence}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).with_context(|| format!("create {}", path.display())),
        }
    }
}

fn flush_snapshot(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

fn remove_snapshot_temp(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::error!(
            "remove temporary bookmark snapshot {}: {error}",
            path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tree: &mut Bookmarks, parent: BookmarkId, title: &str) -> BookmarkId {
        tree.insert(parent, Kind::Folder, title.into(), None, 123)
            .unwrap()
    }

    fn link(tree: &mut Bookmarks, title: &str, url: &str) -> BookmarkId {
        tree.insert(OTHER, Kind::Bookmark, title.into(), Some(url.into()), 456)
            .unwrap()
    }

    #[test]
    fn roots_and_edits_round_trip_without_overwriting_on_import() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser/bookmarks.json");
        let mut tree = Bookmarks::load(&path).unwrap();
        for (id, title) in ROOTS {
            assert_eq!(tree.node(id).unwrap().title, title);
            assert_eq!(tree.node(id).unwrap().parent, None);
        }
        let id = link(&mut tree, "Old", "https://example.org");
        tree.save_new(&path).unwrap();
        tree.edit(id, "New".into(), Some("https://example.net".into()))
            .unwrap();
        assert!(tree.save_new(&path).is_err());
        assert!(
            Bookmarks::load(&path)
                .unwrap()
                .contains_url("https://example.org")
        );
        tree.save(&path).unwrap();
        let saved = Bookmarks::load(&path).unwrap();
        let entry = saved.node(id).unwrap();
        assert_eq!((entry.title.as_str(), entry.added), ("New", 456));
        assert!(saved.contains_url("https://example.net"));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn moves_reorder_siblings_and_preserve_the_branch() {
        let mut tree = Bookmarks::default();
        let first = folder(&mut tree, OTHER, "First");
        let second = folder(&mut tree, OTHER, "Second");
        let child = folder(&mut tree, first, "Child");
        tree.move_to(first, Drop::After(second)).unwrap();
        let ids: Vec<_> = tree
            .children(OTHER)
            .into_iter()
            .map(|node| node.id)
            .collect();
        assert_eq!(ids, [second, first]);
        assert!(!tree.can_drop(first, Drop::Inside(child)));
        assert!(tree.move_to(first, Drop::Inside(child)).is_err());
        tree.move_to(first, Drop::Inside(second)).unwrap();
        assert_eq!(tree.children(second)[0].id, first);
        assert_eq!(tree.children(first)[0].id, child);
        tree.move_to(first, Drop::Before(second)).unwrap();
        assert_eq!(tree.children(OTHER)[0].id, first);
        tree.delete(first).unwrap();
        assert!(tree.node(child).is_none());
        assert_eq!(tree.node(second).unwrap().index, 0);
        assert!(tree.delete(OTHER).is_err());
    }

    #[test]
    fn sorting_preserves_separators_and_reindexes_siblings() {
        let mut tree = Bookmarks::default();
        let zulu = link(&mut tree, "Zulu", "https://example.org/z");
        let atlas = link(&mut tree, "atlas", "https://example.org/a");
        let divider = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 700)
            .unwrap();
        let birch = link(&mut tree, "Birch", "https://example.org/b");
        tree.sort(OTHER, Sort::Title, false);
        let children = tree.children(OTHER);
        let ids: Vec<_> = children.iter().map(|node| node.id).collect();
        assert_eq!(ids, [atlas, zulu, divider, birch]);
        assert!(
            children
                .iter()
                .enumerate()
                .all(|(index, node)| node.index == index)
        );
        tree.sort(OTHER, Sort::Url, true);
        assert_eq!(tree.children(OTHER)[0].id, zulu);
    }

    #[test]
    fn sorting_by_added_time_keeps_original_timestamps() {
        let mut tree = Bookmarks::default();
        let newer = tree
            .insert(MENU, Kind::Folder, "Newer".into(), None, 800)
            .unwrap();
        let older = tree
            .insert(MENU, Kind::Folder, "Older".into(), None, 200)
            .unwrap();
        tree.sort(MENU, Sort::Added, false);
        let ordered: Vec<_> = tree
            .children(MENU)
            .iter()
            .map(|node| (node.id, node.added))
            .collect();
        assert_eq!(ordered, [(older, 200), (newer, 800)]);
        tree.sort(MENU, Sort::Added, true);
        assert_eq!(tree.children(MENU)[0].id, newer);
    }
}
