//! The bookmark tree and its on-disk snapshot.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

#[path = "bookmarks/folding.rs"]
mod folding;
pub use folding::{BookmarkFolds, BookmarkViewKey};
#[path = "bookmarks/operations.rs"]
mod operations;
pub use operations::{DeletedBookmarks, SavedBookmark, TabBookmark, TabBookmarkDetails};
#[cfg(test)]
#[path = "bookmarks/invariant_fuzz.rs"]
mod invariant_fuzz;
#[path = "bookmarks/sorting.rs"]
mod sorting;

pub type BookmarkId = u64;
pub const TOOLBAR: BookmarkId = 1;
pub const MENU: BookmarkId = 2;
pub const OTHER: BookmarkId = 3;
pub const ROOTS: [(BookmarkId, &str); 3] = [
    (TOOLBAR, "Bookmarks Toolbar"),
    (MENU, "Bookmarks Menu"),
    (OTHER, "Other Bookmarks"),
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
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
    /// A saved tab group with no page of its own, even if a child has the same title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folder_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TabBookmarkDetails>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folds: Vec<folding::ViewFolds>,
}

impl Default for Bookmarks {
    fn default() -> Self {
        let nodes = ROOTS
            .iter()
            .enumerate()
            .map(|(index, &(id, title))| Node {
                id,
                kind: Kind::Folder,
                folder_only: false,
                tab: None,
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
            folds: Vec::new(),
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
        Ok(base.join(crate::APP_ID).join("bookmarks.json"))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
        };
        let tree: Self =
            serde_json::from_slice(&data).with_context(|| format!("decode {}", path.display()))?;
        drop(data);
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
        let folder = path
            .parent()
            .context("bookmark store has no parent directory")?;
        fs::create_dir_all(folder).with_context(|| format!("create {}", folder.display()))?;
        let (temp, file) = create_snapshot_temp(folder)?;
        let result = flush_snapshot(file, self).and_then(|()| install(&temp, path));
        remove_snapshot_temp(&temp);
        result.with_context(|| format!("write {}", path.display()))
    }

    pub fn node(&self, id: BookmarkId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn retain_existing_ids(&self, ids: &mut HashSet<BookmarkId>) {
        if ids.len() <= 1 {
            ids.retain(|id| self.node(*id).is_some());
            return;
        }
        *ids = self
            .nodes
            .iter()
            .filter_map(|node| ids.contains(&node.id).then_some(node.id))
            .collect();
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
        self.child_lists_matching(|_| true)
    }

    fn child_lists_matching(
        &self,
        include: impl Fn(&Node) -> bool,
    ) -> HashMap<BookmarkId, Vec<&Node>> {
        let mut lists = self.unordered_child_lists(include);
        for list in lists.values_mut() {
            list.sort_by_key(|node| node.index);
        }
        lists
    }

    fn unordered_child_lists(
        &self,
        include: impl Fn(&Node) -> bool,
    ) -> HashMap<BookmarkId, Vec<&Node>> {
        let mut lists: HashMap<_, Vec<_>> = HashMap::new();
        for node in self.nodes.iter().filter(|node| include(node)) {
            if let Some(parent) = node.parent {
                lists.entry(parent).or_default().push(node);
            }
        }
        lists
    }

    /// Visits display rows in preorder, descending only when the visitor permits it.
    pub fn visit_rows<'a>(
        &'a self,
        root: Option<BookmarkId>,
        mut visit: impl FnMut(&'a Node, usize, bool) -> bool,
    ) {
        let mut children = self.unordered_child_lists(|_| true);
        let mut roots = match root {
            Some(root) => children.remove(&root).unwrap_or_default(),
            None => ROOTS.iter().filter_map(|&(id, _)| self.node(id)).collect(),
        };
        if root.is_some() {
            roots.sort_by_key(|node| node.index);
        }
        let mut pending: Vec<_> = roots.into_iter().rev().map(|node| (node, 0)).collect();
        while let Some((node, depth)) = pending.pop() {
            let list = children.get_mut(&node.id);
            if visit(node, depth, list.is_some())
                && let Some(list) = list
            {
                list.sort_by_key(|node| node.index);
                pending.extend(list.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
    }

    pub fn urls(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|node| node.url.as_deref())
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
        let index = self.child_count(parent);
        Ok(self
            .append_bookmark(parent, index, kind, title, url, added)?
            .id)
    }

    fn child_count(&self, parent: BookmarkId) -> usize {
        self.nodes
            .iter()
            .filter(|node| node.parent == Some(parent))
            .count()
    }

    fn append_bookmark(
        &mut self,
        parent: BookmarkId,
        index: usize,
        kind: Kind,
        title: String,
        url: Option<String>,
        added: i64,
    ) -> Result<&mut Node> {
        validate_content(kind, &title, url.as_deref())?;
        let id = self.next_id;
        self.next_id = id.checked_add(1).context("bookmark IDs exhausted")?;
        self.nodes.push(Node {
            id,
            kind,
            folder_only: false,
            tab: None,
            title,
            url,
            parent: Some(parent),
            index,
            added,
        });
        Ok(self.nodes.last_mut().expect("appended bookmark"))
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
        let position = self.removable_position(id)?;
        let source = &self.nodes[position];
        if source.kind != Kind::Folder {
            self.remove_leaf_at(position);
            return Ok(());
        }
        let (parent, index) = (source.parent, source.index);
        let descendants = self.descendant_ids(id);
        self.nodes.retain_mut(|node| {
            if node.id == id || descendants.contains(&node.id) {
                return false;
            }
            if node.parent == parent && node.index > index {
                node.index -= 1;
            }
            true
        });
        Ok(())
    }

    fn removable_position(&self, id: BookmarkId) -> Result<usize> {
        self.nodes
            .iter()
            .position(|node| node.id == id && node.parent.is_some())
            .context("bookmark is missing or is a root")
    }

    fn remove_leaf_at(&mut self, position: usize) -> Node {
        let removed = self.nodes.remove(position);
        for node in &mut self.nodes {
            if node.parent == removed.parent && node.index > removed.index {
                node.index -= 1;
            }
        }
        removed
    }

    pub fn move_to(&mut self, id: BookmarkId, target: Drop) -> Result<()> {
        let source = self
            .node(id)
            .filter(|node| node.parent.is_some())
            .context("bookmark is missing or is a root")?;
        let (from, old_index) = (source.parent, source.index);
        let parent = self.drop_parent(id, target)?;
        let slot = self.drop_slot(target)?;
        // The drop slot is measured before the source is removed.
        let same_parent = from == Some(parent);
        let new_index = slot - usize::from(same_parent && old_index < slot);
        if same_parent && new_index == old_index {
            return Ok(());
        }
        for node in &mut self.nodes {
            if node.id == id {
                node.parent = Some(parent);
                node.index = new_index;
            } else {
                let close_gap = node.parent == from && node.index > old_index;
                let make_room = node.parent == Some(parent) && node.index >= slot;
                node.index = node.index - usize::from(close_gap) + usize::from(make_room);
            }
        }
        Ok(())
    }

    pub fn can_drop(&self, id: BookmarkId, target: Drop) -> bool {
        self.parent(id).is_ok() && self.drop_parent(id, target).is_ok()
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

    fn drop_slot(&self, target: Drop) -> Result<usize> {
        let (anchor, offset) = match target {
            Drop::Inside(parent) => return Ok(self.child_count(parent)),
            Drop::Before(id) => (id, 0),
            Drop::After(id) => (id, 1),
        };
        let node = self
            .node(anchor)
            .context("bookmark drop target is missing")?;
        Ok(node.index + offset)
    }

    fn descendant_ids(&self, root: BookmarkId) -> HashSet<BookmarkId> {
        let mut ids = HashSet::new();
        let children = self.unordered_child_lists(|_| true);
        let mut folders = vec![root];
        while let Some(folder) = folders.pop() {
            let Some(nodes) = children.get(&folder) else {
                continue;
            };
            for node in nodes {
                ids.insert(node.id);
                if node.kind == Kind::Folder {
                    folders.push(node.id);
                }
            }
        }
        ids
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

    pub(crate) fn validate(&self) -> Result<()> {
        let by_id: HashMap<_, _> = self.nodes.iter().map(|node| (node.id, node)).collect();
        ensure!(!by_id.contains_key(&0), "invalid bookmark ID");
        ensure!(by_id.len() == self.nodes.len(), "duplicate bookmark ID");
        ensure!(
            by_id.keys().all(|&id| id < self.next_id),
            "invalid next bookmark ID"
        );
        let roots = Self::default();
        for root in &roots.nodes {
            ensure!(
                by_id.get(&root.id).copied() == Some(root),
                "invalid bookmark root"
            );
        }
        for node in self.nodes.iter().filter(|node| node.id > OTHER) {
            validate_content(node.kind, &node.title, node.url.as_deref())?;
            let parent = node.parent.context("bookmark is missing or is a root")?;
            ensure!(
                by_id
                    .get(&parent)
                    .is_some_and(|node| node.kind == Kind::Folder),
                "bookmark parent is not a folder"
            );
        }
        let child_lists = self.child_lists();
        for (parent, children) in &child_lists {
            let contiguous = children
                .iter()
                .enumerate()
                .all(|(index, node)| node.index == index);
            ensure!(
                contiguous,
                "invalid child order in bookmark folder {parent}"
            );
        }
        // With a valid parent for each nonroot, a disconnected branch must contain a cycle.
        ensure!(
            count_rooted_nodes(&child_lists) == self.nodes.len(),
            "cyclic bookmark ancestry"
        );
        Ok(())
    }
}

fn count_rooted_nodes(children: &HashMap<BookmarkId, Vec<&Node>>) -> usize {
    let mut pending: Vec<_> = ROOTS.iter().map(|&(id, _)| id).collect();
    let mut count = 0;
    while let Some(id) = pending.pop() {
        count += 1;
        if let Some(branch) = children.get(&id) {
            pending.extend(branch.iter().map(|node| node.id));
        }
    }
    count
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

fn flush_snapshot(file: File, tree: &Bookmarks) -> io::Result<()> {
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, tree)?;
    writer.flush()?;
    writer.get_ref().sync_all()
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
    use std::fs;

    use super::{BookmarkId, Bookmarks, Drop, Kind, MENU, OTHER, ROOTS};

    fn folder(tree: &mut Bookmarks, parent: BookmarkId, title: &str) -> BookmarkId {
        tree.insert(parent, Kind::Folder, title.into(), None, 123)
            .unwrap()
    }

    fn link(tree: &mut Bookmarks, title: &str, url: &str) -> BookmarkId {
        tree.insert(OTHER, Kind::Bookmark, title.into(), Some(url.into()), 456)
            .unwrap()
    }

    #[test]
    fn unreadable_and_unwritable_stores_report_errors_instead_of_empty_bookmarks() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        // Only a missing file means "no bookmarks yet".
        assert!(Bookmarks::load(&directory.path().join("missing.json")).is_ok());
        let error = Bookmarks::load(directory.path()).unwrap_err();
        assert!(format!("{error:#}").starts_with("read "), "{error:#}");

        let locked = directory.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let result = Bookmarks::default().save(&locked.join("bookmarks.json"));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let error = result.unwrap_err();
        assert!(format!("{error:#}").starts_with("create "), "{error:#}");
    }

    #[test]
    fn bookmark_snapshot_reports_a_buffered_write_failure() {
        let file = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let error = super::flush_snapshot(file, &Bookmarks::default()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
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
        let original = fs::read(&path).unwrap();
        tree.edit(id, "New".into(), Some("https://example.net".into()))
            .unwrap();

        let error = tree.save_new(&path).unwrap_err();
        let cause = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(cause.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        tree.save(&path).unwrap();
        let saved = Bookmarks::load(&path).unwrap();
        let entry = saved.node(id).unwrap();
        assert_eq!((entry.title.as_str(), entry.added), ("New", 456));
        assert!(saved.contains_url("https://example.net"));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_bookmark_urls_do_not_change_saved_rows_or_consume_an_id() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let id = link(&mut tree, "Saved", "https://example.org/research");
        let original = tree.node(id).unwrap().clone();

        let invalid_url = Some("research/notes".into());
        let error = tree
            .edit(id, "Rejected edit".into(), invalid_url.clone())
            .unwrap_err();
        assert_eq!(error.to_string(), "enter a complete URL");
        let error = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "Rejected insert".into(),
                invalid_url,
                500,
            )
            .unwrap_err();
        assert_eq!(error.to_string(), "enter a complete URL");

        let next = link(&mut tree, "Next", "https://example.org/next");
        assert_eq!(next, id + 1);
        tree.save(&path).unwrap();
        let reopened = Bookmarks::load(&path).unwrap();
        let children = reopened.children(OTHER);
        assert_eq!(children.len(), 2);
        assert_eq!(children[0], &original);
        assert_eq!((children[1].id, children[1].title.as_str()), (next, "Next"));
    }

    #[test]
    fn loading_rejects_duplicate_ids_before_an_invalid_next_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let first = link(&mut tree, "First", "https://example.org/first");
        let second = link(&mut tree, "Second", "https://example.org/second");
        tree.nodes
            .iter_mut()
            .find(|node| node.id == second)
            .unwrap()
            .id = first;

        for next_id in [tree.next_id, first] {
            tree.next_id = next_id;
            tree.save(&path).unwrap();
            let error = Bookmarks::load(&path).unwrap_err();
            assert_eq!(error.root_cause().to_string(), "duplicate bookmark ID");
        }
    }

    #[test]
    fn loading_requires_next_id_above_every_existing_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let last = link(&mut tree, "Last", "https://example.org/last");

        tree.next_id = last;
        tree.save(&path).unwrap();
        let error = Bookmarks::load(&path).unwrap_err();
        assert_eq!(error.root_cause().to_string(), "invalid next bookmark ID");

        tree.next_id = last + 1;
        tree.save(&path).unwrap();
        let mut reopened = Bookmarks::load(&path).unwrap();
        assert_eq!(
            link(&mut reopened, "New", "https://example.org/new"),
            last + 1
        );
    }

    #[test]
    fn loading_rejects_disconnected_cycles_and_invalid_parents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let bookmark = link(&mut tree, "Link", "https://example.org");
        let outer = folder(&mut tree, OTHER, "Outer");
        let inner = folder(&mut tree, outer, "Inner");
        for (parent, message) in [
            (inner, "cyclic bookmark ancestry"),
            (bookmark, "bookmark parent is not a folder"),
            (999, "bookmark parent is not a folder"),
        ] {
            let mut broken = tree.clone();
            let moved = broken
                .nodes
                .iter_mut()
                .find(|node| node.id == outer)
                .unwrap();
            moved.parent = Some(parent);
            moved.index = 0;
            broken.save(&path).unwrap();
            let error = Bookmarks::load(&path).unwrap_err();
            assert!(format!("{error:#}").contains(message), "{error:#}");
        }
    }

    #[test]
    fn loading_rejects_changed_roots_and_child_index_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let first = link(&mut tree, "First", "https://example.org/first");
        link(&mut tree, "Second", "https://example.org/second");
        fn node(tree: &mut Bookmarks, id: BookmarkId) -> &mut super::Node {
            tree.nodes.iter_mut().find(|node| node.id == id).unwrap()
        }

        let mut renamed_root = tree.clone();
        node(&mut renamed_root, MENU).title = "Renamed menu".into();
        let mut gap = tree.clone();
        node(&mut gap, first).index = 2;
        for (broken, message) in [
            (renamed_root, "invalid bookmark root".to_owned()),
            (
                gap,
                format!("invalid child order in bookmark folder {OTHER}"),
            ),
        ] {
            broken.save(&path).unwrap();
            let error = Bookmarks::load(&path).unwrap_err();
            assert_eq!(error.root_cause().to_string(), message);
        }
    }

    #[test]
    fn deleting_a_bookmark_closes_only_its_sibling_gap_after_reordering() {
        let mut tree = Bookmarks::default();
        let a = link(&mut tree, "A", "https://example.test/a");
        let b = link(&mut tree, "B", "https://example.test/b");
        let c = link(&mut tree, "C", "https://example.test/c");
        let sibling = folder(&mut tree, OTHER, "Sibling");
        let nested = folder(&mut tree, sibling, "Nested");
        let separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 1)
            .unwrap();
        let other = folder(&mut tree, MENU, "Other");
        let child = folder(&mut tree, other, "Child");
        tree.move_to(c, Drop::Before(a)).unwrap();
        tree.move_to(separator, Drop::Before(b)).unwrap();
        tree.delete(a).unwrap();
        let siblings = |tree: &Bookmarks| {
            tree.children(OTHER)
                .iter()
                .map(|node| (node.id, node.index))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            siblings(&tree),
            [(c, 0), (separator, 1), (b, 2), (sibling, 3)]
        );
        tree.delete(separator).unwrap();
        assert_eq!(siblings(&tree), [(c, 0), (b, 1), (sibling, 2)]);
        assert_eq!(tree.children(sibling)[0].id, nested);
        assert_eq!(tree.node(child).unwrap().index, 0);
        assert_eq!(
            tree.delete(999).unwrap_err().to_string(),
            "bookmark is missing or is a root"
        );
        tree.validate().unwrap();
    }

    #[test]
    fn row_visitor_keeps_display_order_and_does_not_visit_collapsed_children() {
        let mut tree = Bookmarks::default();
        let a = folder(&mut tree, OTHER, "A");
        let b = folder(&mut tree, OTHER, "B");
        let early = link(&mut tree, "Early", "https://example.test/early");
        let nested = folder(&mut tree, b, "Nested");
        tree.move_to(early, Drop::Inside(nested)).unwrap();
        tree.move_to(b, Drop::Before(a)).unwrap();
        let mut rows = Vec::new();
        tree.visit_rows(Some(OTHER), |node, depth, has_children| {
            rows.push((node.id, depth, has_children));
            node.id != nested
        });
        assert_eq!(rows, [(b, 0, true), (nested, 1, true), (a, 0, false)]);
        rows.clear();
        tree.visit_rows(None, |node, depth, has_children| {
            rows.push((node.id, depth, has_children));
            false
        });
        assert_eq!(rows, [(1, 0, false), (2, 0, false), (OTHER, 0, true)]);
        tree.visit_rows(Some(999), |_, _, _| panic!("missing folder has no rows"));
        tree.validate().unwrap();
    }

    #[test]
    fn deleting_folder_handles_children_stored_before_their_parent() {
        let mut tree = Bookmarks::default();
        let early = link(&mut tree, "Early", "https://example.test/early");
        let late = folder(&mut tree, OTHER, "Late");
        let nested = folder(&mut tree, late, "Nested");
        let keep = link(&mut tree, "Keep", "https://example.test/keep");
        tree.move_to(early, Drop::Inside(nested)).unwrap();
        tree.delete(late).unwrap();
        assert_eq!(
            tree.children(OTHER)
                .iter()
                .map(|node| (node.id, node.index))
                .collect::<Vec<_>>(),
            [(keep, 0)]
        );
        for id in [early, late, nested] {
            assert!(tree.node(id).is_none());
        }
        tree.validate().unwrap();
    }

    #[test]
    fn deleting_a_folder_removes_nested_links_but_keeps_moved_siblings() {
        let mut tree = Bookmarks::default();
        let before = folder(&mut tree, OTHER, "Before");
        let branch = folder(&mut tree, OTHER, "Remove");
        let nested = folder(&mut tree, branch, "Nested");
        let after = folder(&mut tree, OTHER, "After");
        let removed = link(&mut tree, "Remove", "https://example.test/remove");
        tree.move_to(removed, Drop::Inside(nested)).unwrap();
        let kept = folder(&mut tree, branch, "Keep");
        tree.move_to(kept, Drop::Inside(after)).unwrap();
        tree.delete(branch).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        tree.save(&path).unwrap();
        let saved = Bookmarks::load(&path).unwrap();
        for id in [branch, nested, removed] {
            assert!(saved.node(id).is_none());
        }
        let siblings: Vec<_> = saved
            .children(OTHER)
            .iter()
            .map(|n| (n.id, n.index))
            .collect();
        assert_eq!(siblings, [(before, 0), (after, 1)]);
        assert_eq!(saved.children(after)[0].id, kept);
    }

    #[test]
    fn moving_within_a_folder_matches_removal_then_insertion_at_each_anchor() {
        let mut base = Bookmarks::default();
        let ids = ["A", "B", "C", "D"].map(|title| folder(&mut base, OTHER, title));
        folder(&mut base, ids[1], "Nested");
        let original = serde_json::to_vec(&base).unwrap();
        for moved in ids {
            for target in ids
                .iter()
                .filter(|&&id| id != moved)
                .flat_map(|&id| [Drop::Before(id), Drop::After(id)])
                .chain([Drop::Inside(OTHER)])
            {
                let mut expected: Vec<_> = ids.into_iter().filter(|&id| id != moved).collect();
                let slot = match target {
                    Drop::Inside(_) => expected.len(),
                    Drop::Before(anchor) | Drop::After(anchor) => {
                        expected.iter().position(|&id| id == anchor).unwrap()
                            + usize::from(matches!(target, Drop::After(_)))
                    }
                };
                expected.insert(slot, moved);
                let mut tree = base.clone();
                tree.move_to(moved, target).unwrap();
                tree.validate().unwrap();
                let actual: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
                assert_eq!(actual, expected, "move {moved} to {target:?}");
                if expected == ids {
                    assert_eq!(serde_json::to_vec(&tree).unwrap(), original);
                }
            }
        }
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
}
