use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{BookmarkId, Bookmarks, Drop, Kind, Node, OTHER, ROOTS};

pub struct DeletedBookmarks(Vec<Node>);

impl DeletedBookmarks {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBookmark {
    pub id: u64,
    pub parent: Option<u64>,
    pub title: String,
    pub url: Option<String>,
    pub details: Option<TabBookmarkDetails>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct TabBookmarkDetails {
    pub pinned: bool,
    pub folded: bool,
    pub color: Option<u32>,
    pub container: Option<String>,
    pub custom_title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBookmark {
    pub kind: Kind,
    pub title: String,
    pub url: Option<String>,
    pub children: Vec<Self>,
    folder_only: bool,
    pub details: Option<TabBookmarkDetails>,
}

impl SavedBookmark {
    pub fn link(title: String, url: String) -> Self {
        Self {
            kind: Kind::Bookmark,
            title,
            url: Some(url),
            children: Vec::new(),
            folder_only: false,
            details: None,
        }
    }

    pub fn from_tabs(tabs: &[TabBookmark], preserve_tree: bool) -> Vec<Self> {
        if !preserve_tree {
            return tabs.iter().filter_map(tab_link).collect();
        }
        let ids: HashSet<_> = tabs.iter().map(|tab| tab.id).collect();
        let mut groups: HashMap<_, Vec<_>> = HashMap::new();
        for tab in tabs {
            let parent = tab.parent.filter(|id| ids.contains(id));
            groups.entry(parent).or_default().push(tab);
        }
        encode_tabs(None, &mut groups)
    }
}

fn tab_link(tab: &TabBookmark) -> Option<SavedBookmark> {
    let mut link = SavedBookmark::link(tab.title.clone(), tab.url.clone()?);
    link.details = tab.details.clone();
    Some(link)
}

fn encode_tabs(
    parent: Option<u64>,
    groups: &mut HashMap<Option<u64>, Vec<&TabBookmark>>,
) -> Vec<SavedBookmark> {
    groups
        .remove(&parent)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|tab| {
            let mut children = encode_tabs(Some(tab.id), groups);
            if children.is_empty() && tab.url.is_some() {
                return tab_link(tab);
            }
            if let Some(link) = tab_link(tab) {
                children.insert(0, link);
            }
            Some(SavedBookmark {
                kind: Kind::Folder,
                title: tab.title.clone(),
                url: None,
                children,
                folder_only: tab.url.is_none(),
                details: tab.details.clone(),
            })
        })
        .collect()
}

impl Bookmarks {
    /// Walk the selected branches in tree order, even when an ancestor and child are both selected.
    pub fn ordered_selection(&self, ids: &[BookmarkId], descendants: bool) -> Vec<&Node> {
        if ids.is_empty() {
            return Vec::new();
        }
        if let [id] = ids {
            let Some(node) = self.node(*id) else {
                return Vec::new();
            };
            if !descendants || node.kind != Kind::Folder {
                return vec![node];
            }
            return self.walk_ordered_selection(&HashSet::new(), true, vec![(node, true)]);
        }
        let stack = ROOTS
            .iter()
            .rev()
            .filter_map(|(id, _)| self.node(*id))
            .map(|node| (node, false))
            .collect();
        let explicit = ids.iter().copied().collect();
        self.walk_ordered_selection(&explicit, descendants, stack)
    }

    fn walk_ordered_selection<'a>(
        &'a self,
        ids: &HashSet<BookmarkId>,
        descendants: bool,
        mut stack: Vec<(&'a Node, bool)>,
    ) -> Vec<&'a Node> {
        let mut children = self.unordered_child_lists(|_| true);
        let mut ordered = Vec::new();
        while let Some((node, inherited)) = stack.pop() {
            let selected = inherited || ids.contains(&node.id);
            if selected {
                ordered.push(node);
            }
            let include_children = descendants && selected;
            if let Some(branch) = children.get_mut(&node.id) {
                branch.sort_by_key(|node| node.index);
                stack.extend(branch.iter().rev().map(|&child| (child, include_children)));
            }
        }
        ordered
    }

    pub fn folder_path(&self, folder: BookmarkId) -> Vec<BookmarkId> {
        let mut path = Vec::new();
        let mut next = self.node(folder).filter(|node| node.kind == Kind::Folder);
        // Ordinary folder paths are short. Index folders once for deep paths.
        const DIRECT_LOOKUPS: usize = 16;
        while let Some(node) = next {
            path.push(node.id);
            if path.len() == DIRECT_LOOKUPS {
                self.extend_indexed_folder_path(&mut path, node.parent);
                break;
            }
            next = node.parent.and_then(|id| self.node(id));
        }
        path
    }

    fn extend_indexed_folder_path(
        &self,
        path: &mut Vec<BookmarkId>,
        mut parent: Option<BookmarkId>,
    ) {
        let folders = self.folder_parent_index();
        while let Some(id) = parent {
            let Some(&next) = folders.get(&id) else { break };
            path.push(id);
            parent = next;
        }
    }

    pub fn folder_counts(&self) -> HashMap<BookmarkId, usize> {
        let mut counts = HashMap::new();
        let mut children: HashMap<_, Vec<_>> = HashMap::new();
        for node in &self.nodes {
            let Some(parent) = node.parent else { continue };
            match node.kind {
                Kind::Bookmark => *counts.entry(parent).or_default() += 1,
                Kind::Folder => children.entry(parent).or_default().push(node),
                Kind::Separator => {}
            }
        }
        // Visit parents before descendants, then accumulate counts in reverse order.
        let mut folders: Vec<_> = ROOTS.iter().filter_map(|(id, _)| self.node(*id)).collect();
        let mut index = 0;
        while let Some(folder) = folders.get(index) {
            if let Some(nested) = children.get(&folder.id) {
                folders.extend(nested.iter().copied());
            }
            index += 1;
        }
        for folder in folders.into_iter().rev() {
            let count = *counts.entry(folder.id).or_default();
            if let Some(parent) = folder.parent {
                *counts.entry(parent).or_default() += count;
            }
        }
        counts
    }

    fn folder_parent_index(&self) -> HashMap<BookmarkId, Option<BookmarkId>> {
        self.nodes
            .iter()
            .filter(|node| node.kind == Kind::Folder)
            .map(|node| (node.id, node.parent))
            .collect()
    }

    pub fn open_rows(&self, urls: &HashSet<&str>) -> HashSet<BookmarkId> {
        let mut open = HashSet::new();
        if urls.is_empty() {
            return open;
        }
        // Short walks cost less than constructing the index.
        const DIRECT_LOOKUPS: usize = 64;
        let mut lookups = 0;
        let mut index = None;
        let mut parent_of = |id| {
            if lookups < DIRECT_LOOKUPS {
                lookups += 1;
                return self.node(id).and_then(|folder| folder.parent);
            }
            index
                .get_or_insert_with(|| self.folder_parent_index())
                .get(&id)
                .copied()
                .flatten()
        };
        for node in &self.nodes {
            if node.url.as_deref().is_some_and(|url| urls.contains(url)) {
                mark_open_branch(node, &mut open, &mut parent_of);
            }
        }
        open
    }

    /// Counts links without sorting them by their addition timestamps.
    pub fn count_matching_links(
        &self,
        root: Option<BookmarkId>,
        matches: impl Fn(&Node) -> bool,
    ) -> usize {
        let matches = |node: &Node| node.kind == Kind::Bookmark && matches(node);
        let Some(root) = root else {
            return self.nodes.iter().filter(|node| matches(node)).count();
        };
        let Some(node) = self.node(root) else {
            return 0;
        };
        if node.kind != Kind::Folder {
            return usize::from(matches(node));
        }
        let mut count = 0;
        self.visit_rows(Some(root), |node, _, _| {
            count += usize::from(matches(node));
            true
        });
        count
    }

    pub fn recent(&self, root: Option<BookmarkId>) -> Vec<&Node> {
        self.recent_matching(root, |_| true)
    }

    pub fn recent_matching(
        &self,
        root: Option<BookmarkId>,
        matches: impl Fn(&Node) -> bool,
    ) -> Vec<&Node> {
        if let Some(id) = root {
            let Some(node) = self.node(id) else {
                return Vec::new();
            };
            if node.kind != Kind::Folder {
                return (node.kind == Kind::Bookmark && matches(node))
                    .then_some(node)
                    .into_iter()
                    .collect();
            }
        }
        let mut rows = Vec::new();
        self.visit_rows(root, |node, _, _| {
            if node.kind == Kind::Bookmark && matches(node) {
                rows.push(node);
            }
            true
        });
        rows.sort_by_key(|node| std::cmp::Reverse(node.added));
        rows
    }

    pub fn folders(&self, hide_inside: &[BookmarkId]) -> Vec<(&Node, usize)> {
        let children = self.child_lists_matching(|node| node.kind == Kind::Folder);
        self.walk_folders(&children, hide_inside)
    }

    fn walk_folders<'a>(
        &'a self,
        children: &HashMap<BookmarkId, Vec<&'a Node>>,
        hide_inside: &[BookmarkId],
    ) -> Vec<(&'a Node, usize)> {
        let excluded: HashSet<_> = hide_inside.iter().copied().collect();
        let mut result = Vec::new();
        let mut stack: Vec<_> = ROOTS
            .iter()
            .rev()
            .filter_map(|(id, _)| self.node(*id))
            .map(|root| (root, 0))
            .collect();
        while let Some((node, depth)) = stack.pop() {
            if excluded.contains(&node.id) {
                continue;
            }
            result.push((node, depth));
            stack.extend(
                children
                    .get(&node.id)
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|&child| (child, depth + 1)),
            );
        }
        result
    }

    fn selection_roots(&self, ids: &[BookmarkId]) -> Vec<BookmarkId> {
        if let [id] = ids {
            return self
                .node(*id)
                .filter(|node| node.parent.is_some())
                .map(|node| node.id)
                .into_iter()
                .collect();
        }
        if ids.is_empty() {
            return Vec::new();
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut roots = Vec::new();
        self.visit_rows(None, |node, _, _| {
            if !selected.contains(&node.id) {
                return true;
            }
            if node.parent.is_some() {
                roots.push(node.id);
            }
            false
        });
        roots
    }

    pub fn move_selected(&mut self, ids: &[BookmarkId], target: Drop) -> Result<()> {
        let roots = self.selection_roots(ids);
        for &id in &roots {
            self.drop_parent(id, target)?;
        }
        let mut destination = target;
        for id in roots {
            self.move_to(id, destination)?;
            destination = Drop::After(id);
        }
        Ok(())
    }

    pub fn copy_selected(&mut self, ids: &[BookmarkId], target: Drop) -> Result<()> {
        let Some((&first, rest)) = ids.split_first() else {
            return Ok(());
        };
        self.parent(first)?;
        let parent = self.drop_parent(first, target)?;
        let originals = self.ordered_selection(ids, true);
        self.validate_remaining_copies(rest, target, parent, &originals)?;
        let slot = self.drop_slot(target)?;
        let next_id = self
            .next_id
            .checked_add(originals.len() as u64)
            .context("bookmark IDs exhausted")?;
        let mut copies = clone_bookmark_branches(originals, self.next_id..next_id, parent);
        place_new_siblings(&mut self.nodes, &mut copies, parent, slot);
        self.nodes.extend(copies);
        self.next_id = next_id;
        Ok(())
    }

    fn validate_remaining_copies(
        &self,
        ids: &[BookmarkId],
        target: Drop,
        parent: BookmarkId,
        originals: &[&Node],
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        // The first source already validated the destination. Check remaining
        // sources in request order with the same error precedence.
        let anchor = match target {
            Drop::Inside(id) | Drop::Before(id) | Drop::After(id) => id,
        };
        let valid: HashSet<_> = originals
            .iter()
            .filter(|node| node.parent.is_some())
            .map(|node| node.id)
            .collect();
        let ancestors: HashSet<_> = self.folder_path(parent).into_iter().collect();
        for id in ids {
            ensure!(valid.contains(id), "bookmark is missing or is a root");
            ensure!(*id != anchor, "cannot drop a bookmark on itself");
            ensure!(
                !ancestors.contains(id),
                "cannot move a folder into its own branch"
            );
        }
        Ok(())
    }

    pub fn delete_selected(&mut self, ids: &[BookmarkId]) -> Result<DeletedBookmarks> {
        let selected = if let [id] = ids {
            let position = self.removable_position(*id)?;
            let node = &self.nodes[position];
            if node.kind != Kind::Folder {
                return Ok(DeletedBookmarks(vec![self.remove_leaf_at(position)]));
            }
            self.walk_ordered_selection(&HashSet::new(), true, vec![(node, true)])
        } else {
            self.ordered_selection(ids, true)
        };
        let removed: HashMap<_, _> = selected
            .iter()
            .filter(|node| node.parent.is_some())
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        ensure!(
            ids.iter().all(|id| removed.contains_key(id)),
            "bookmark is missing or is a root"
        );
        // Tree order gives each surviving parent a sorted list of the gaps to close.
        let mut gaps: HashMap<_, Vec<usize>> = HashMap::new();
        for node in &selected {
            if let Some(parent) = node.parent
                && !removed.contains_key(&parent)
            {
                gaps.entry(parent).or_default().push(node.index);
            }
        }
        // Move the owned rows into Undo, then restore their original tree order.
        let mut deleted: Vec<_> = self
            .nodes
            .extract_if(.., |node| {
                if removed.contains_key(&node.id) {
                    return true;
                }
                if let Some(indices) = node.parent.and_then(|parent| gaps.get(&parent)) {
                    node.index -= indices.partition_point(|&index| index < node.index);
                }
                false
            })
            .collect();
        deleted.sort_unstable_by_key(|node| removed[&node.id]);
        Ok(DeletedBookmarks(deleted))
    }

    pub fn restore_deleted(&mut self, deleted: &DeletedBookmarks) -> Result<()> {
        match deleted.0.as_slice() {
            [] => return Ok(()),
            [node] => return self.restore_single_node(node),
            _ => {}
        }
        let mut positions = HashMap::new();
        let mut children: HashMap<_, Vec<_>> = HashMap::new();
        for (position, node) in self.nodes.iter().enumerate() {
            positions.insert(node.id, position);
            if let Some(parent) = node.parent {
                children.entry(parent).or_default().push(position);
            }
        }
        for node in &deleted.0 {
            let destination =
                restore_destination(node, positions.contains_key(&node.id), |parent| {
                    positions
                        .get(&parent)
                        .is_some_and(|&position| self.nodes[position].kind == Kind::Folder)
                })?;
            let siblings = children.entry(destination).or_default();
            self.restore_node(node, destination, siblings);
            positions.insert(node.id, self.nodes.len() - 1);
        }
        Ok(())
    }

    fn restore_single_node(&mut self, node: &Node) -> Result<()> {
        let destination = restore_destination(node, self.node(node.id).is_some(), |parent| {
            self.is_folder(parent)
        })?;
        let index = self
            .nodes
            .iter_mut()
            .filter(|sibling| sibling.parent == Some(destination))
            .map(|sibling| shift_sibling_for_restore(sibling, node.index))
            .sum();
        self.append_restored_node(node, destination, index);
        Ok(())
    }

    fn restore_node(&mut self, node: &Node, destination: BookmarkId, siblings: &mut Vec<usize>) {
        let index = siblings
            .iter()
            .map(|&position| shift_sibling_for_restore(&mut self.nodes[position], node.index))
            .sum();
        siblings.push(self.nodes.len());
        self.append_restored_node(node, destination, index);
    }

    fn append_restored_node(&mut self, node: &Node, destination: BookmarkId, index: usize) {
        self.nodes.push(Node {
            parent: Some(destination),
            index,
            ..node.clone()
        });
    }

    pub fn insert_saved(
        &mut self,
        parent: BookmarkId,
        entries: &[SavedBookmark],
        added: i64,
    ) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        ensure!(
            self.is_folder(parent),
            "destination is not a bookmark folder"
        );
        let index = self.child_count(parent);
        self.append_saved_entries(parent, entries, added, index)
    }

    pub fn insert_saved_at(
        &mut self,
        target: Drop,
        entries: &[SavedBookmark],
        added: i64,
    ) -> Result<()> {
        let parent = match target {
            Drop::Inside(folder) => return self.insert_saved(folder, entries, added),
            Drop::Before(anchor) | Drop::After(anchor) => self.parent(anchor)?,
        };
        let first_new = self.nodes.len();
        self.insert_saved(parent, entries, added)?;
        if entries.is_empty() {
            return Ok(());
        }
        let slot = self.drop_slot(target)?;
        let (existing, appended) = self.nodes.split_at_mut(first_new);
        place_new_siblings(existing, appended, parent, slot);
        Ok(())
    }

    /// Reuse matching entries in the same folder, place saved tabs first, and report old entries.
    pub fn refresh_saved(
        &mut self,
        parent: BookmarkId,
        entries: &[SavedBookmark],
        added: i64,
    ) -> Result<Vec<BookmarkId>> {
        ensure!(
            entries.is_empty() || self.is_folder(parent),
            "destination is not a bookmark folder"
        );
        let nested = entries.iter().any(|entry| entry.kind == Kind::Folder);
        let mut children: HashMap<_, Vec<_>> = HashMap::new();
        for (position, node) in self.nodes.iter().enumerate() {
            if let Some(folder) = node.parent.filter(|&folder| nested || folder == parent) {
                children.entry(folder).or_default().push(position);
            }
        }
        self.refresh_saved_entries(parent, entries, added, &mut children)
    }

    fn append_saved_entries(
        &mut self,
        parent: BookmarkId,
        entries: &[SavedBookmark],
        added: i64,
        start_index: usize,
    ) -> Result<()> {
        for (index, entry) in (start_index..).zip(entries) {
            let id = self.save_entry(parent, index, entry, added, None)?;
            if entry.kind == Kind::Folder {
                self.append_saved_entries(id, &entry.children, added, 0)?;
            }
        }
        Ok(())
    }

    fn refresh_saved_entries(
        &mut self,
        parent: BookmarkId,
        entries: &[SavedBookmark],
        added: i64,
        children: &mut HashMap<BookmarkId, Vec<usize>>,
    ) -> Result<Vec<BookmarkId>> {
        // Each existing folder is matched at most once: its parent consumes its match.
        let siblings = children.remove(&parent).unwrap_or_default();
        let mut index = siblings.len();
        let (matches, old) = match_saved_entries(&self.nodes, siblings, entries);
        let mut saved = Vec::with_capacity(entries.len());
        let mut unused = Vec::new();
        for (entry, matched) in entries.iter().zip(matches) {
            let position = matched.unwrap_or(self.nodes.len());
            let id = self.save_entry(parent, index, entry, added, matched)?;
            index += usize::from(matched.is_none());
            saved.push(position);
            if entry.kind != Kind::Folder {
                continue;
            }
            if matched.is_some() {
                unused.extend(self.refresh_saved_entries(id, &entry.children, added, children)?);
            } else {
                self.append_saved_entries(id, &entry.children, added, 0)?;
            }
        }
        for (index, position) in saved.into_iter().chain(old.iter().copied()).enumerate() {
            self.nodes[position].index = index;
        }
        unused.extend(old.into_iter().map(|position| self.nodes[position].id));
        Ok(unused)
    }

    fn save_entry(
        &mut self,
        parent: BookmarkId,
        index: usize,
        entry: &SavedBookmark,
        added: i64,
        matched: Option<usize>,
    ) -> Result<BookmarkId> {
        let node = match matched {
            // Saving entries only appends nodes; the existing vector positions remain valid.
            Some(position) => &mut self.nodes[position],
            None => self.append_bookmark(
                parent,
                index,
                entry.kind,
                entry.title.clone(),
                entry.url.clone(),
                added,
            )?,
        };
        node.tab = entry.details.clone();
        node.folder_only = entry.folder_only;
        Ok(node.id)
    }

    pub fn is_folder_parent_page(&self, id: BookmarkId) -> bool {
        let Some(folder) = self.node(id).filter(|node| node.kind == Kind::Folder) else {
            return false;
        };
        !folder.folder_only
            && self
                .nodes
                .iter()
                .any(|child| is_first_matching_link(folder, child))
    }

    pub fn restore_tabs(&self, ids: &[BookmarkId], preserve_tree: bool) -> Vec<TabBookmark> {
        let nodes = self.ordered_selection(ids, true);
        if !preserve_tree {
            return nodes
                .into_iter()
                .filter_map(|node| restore_link(node, None))
                .collect();
        }
        let mut nodes = nodes.into_iter().peekable();
        let mut folders = HashSet::new();
        let mut tabs = Vec::new();
        while let Some(node) = nodes.next() {
            let parent = node.parent.filter(|id| folders.contains(id));
            if node.kind == Kind::Folder {
                folders.insert(node.id);
                // In tree order the folder's own page, if present, is the next row.
                let page =
                    nodes.next_if(|child| !node.folder_only && is_first_matching_link(node, child));
                tabs.push(TabBookmark {
                    id: node.id,
                    parent,
                    title: node.title.clone(),
                    url: page.and_then(|child| child.url.clone()),
                    details: node.tab.clone(),
                });
            } else if let Some(link) = restore_link(node, parent) {
                tabs.push(link);
            }
        }
        tabs
    }
}

/// New sibling roots arrive in display order, interleaved with their descendants.
fn place_new_siblings(
    existing: &mut [Node],
    appended: &mut [Node],
    parent: BookmarkId,
    slot: usize,
) {
    let mut end = slot;
    for node in appended
        .iter_mut()
        .filter(|node| node.parent == Some(parent))
    {
        node.index = end;
        end += 1;
    }
    let count = end - slot;
    for node in existing
        .iter_mut()
        .filter(|node| node.parent == Some(parent) && node.index >= slot)
    {
        node.index += count;
    }
}

fn mark_open_branch(
    node: &Node,
    open: &mut HashSet<BookmarkId>,
    parent_of: &mut impl FnMut(BookmarkId) -> Option<BookmarkId>,
) {
    open.insert(node.id);
    let mut next = node.parent;
    while let Some(parent) = next {
        if !open.insert(parent) {
            break;
        }
        next = parent_of(parent);
    }
}

/// Makes room for a restored bookmark and counts this sibling if it stays before it.
fn shift_sibling_for_restore(sibling: &mut Node, saved_index: usize) -> usize {
    if sibling.index < saved_index {
        return 1;
    }
    sibling.index += 1;
    0
}

fn restore_destination(
    node: &Node,
    exists: bool,
    is_folder: impl Fn(BookmarkId) -> bool,
) -> Result<BookmarkId> {
    ensure!(!exists, "bookmark already exists");
    let parent = node.parent.context("cannot restore a root bookmark")?;
    // A different window can remove the original parent before Undo is pressed.
    Ok(if is_folder(parent) { parent } else { OTHER })
}

fn match_saved_entries(
    nodes: &[Node],
    mut siblings: Vec<usize>,
    entries: &[SavedBookmark],
) -> (Vec<Option<usize>>, Vec<usize>) {
    siblings.sort_by_key(|&position| nodes[position].index);
    if entries.is_empty() {
        return (Vec::new(), siblings);
    }
    let mut candidates: HashMap<_, Vec<_>> = HashMap::new();
    // Pop duplicate matches in the folder's display order.
    for (slot, &position) in siblings.iter().enumerate().rev() {
        let node = &nodes[position];
        let key = (node.kind, node.title.as_str(), node.url.as_deref());
        candidates.entry(key).or_default().push(slot);
    }
    let mut reused = vec![false; siblings.len()];
    let matches = entries
        .iter()
        .map(|entry| {
            let key = (entry.kind, entry.title.as_str(), entry.url.as_deref());
            let slot = candidates.get_mut(&key).and_then(Vec::pop)?;
            reused[slot] = true;
            Some(siblings[slot])
        })
        .collect();
    let mut reused = reused.into_iter();
    siblings.retain(|_| !reused.next().expect("one match flag per sibling"));
    (matches, siblings)
}

fn is_first_matching_link(folder: &Node, child: &Node) -> bool {
    child.parent == Some(folder.id)
        && child.index == 0
        && child.url.is_some()
        && child.title == folder.title
}

fn clone_bookmark_branches(
    originals: Vec<&Node>,
    new_ids: std::ops::Range<BookmarkId>,
    destination: BookmarkId,
) -> Vec<Node> {
    let mut copied_ids = HashMap::new();
    originals
        .into_iter()
        .zip(new_ids)
        .map(|(original, id)| {
            let parent = original
                .parent
                .and_then(|parent| copied_ids.get(&parent).copied());
            copied_ids.insert(original.id, id);
            Node {
                id,
                parent: Some(parent.unwrap_or(destination)),
                ..original.clone()
            }
        })
        .collect()
}

fn restore_link(node: &Node, parent: Option<u64>) -> Option<TabBookmark> {
    Some(TabBookmark {
        id: node.id,
        parent,
        title: node.title.clone(),
        url: Some(node.url.clone()?),
        details: node.tab.clone(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::{
        Bookmarks, DeletedBookmarks, Drop, Kind, OTHER, ROOTS, SavedBookmark, TabBookmark,
        TabBookmarkDetails,
    };

    fn page(id: u64, parent: Option<u64>, title: &str) -> TabBookmark {
        TabBookmark {
            id,
            parent,
            title: title.into(),
            url: Some(format!("https://example.test/{title}")),
            details: None,
        }
    }

    #[test]
    fn panel_bookmark_metadata_survives_refresh_and_snapshot_reload() {
        const SAVED_TAB_COLOR: u32 = 0x114488;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let mut pin = page(11, None, "Calendar");
        pin.details = Some(TabBookmarkDetails {
            pinned: true,
            container: Some("work".into()),
            color: Some(SAVED_TAB_COLOR),
            custom_title: Some("Calendar".into()),
            ..Default::default()
        });
        let mut branch = page(12, None, "Research");
        branch.details = Some(TabBookmarkDetails {
            folded: true,
            ..Default::default()
        });
        let child = page(13, Some(12), "Notes");
        let tabs = [pin, branch, child];
        let saved = SavedBookmark::from_tabs(&tabs, true);
        assert!(tree.refresh_saved(OTHER, &saved, 123).unwrap().is_empty());
        assert!(tree.refresh_saved(OTHER, &saved, 124).unwrap().is_empty());
        tree.save(&path).unwrap();
        let reopened = Bookmarks::load(&path).unwrap();
        let restored = reopened.restore_tabs(&[OTHER], true);
        assert_eq!(restored[1].details, tabs[0].details);
        assert_eq!(restored[2].details, tabs[1].details);
        assert_eq!(restored[3].parent, Some(restored[2].id));
    }

    #[test]
    fn editing_a_saved_tab_bookmark_preserves_metadata_and_identity_after_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let mut tab = page(11, None, "Calendar");
        tab.details = Some(TabBookmarkDetails {
            pinned: true,
            container: Some("work".into()),
            color: Some(0x114488),
            custom_title: Some("Schedule".into()),
            ..Default::default()
        });
        let saved = SavedBookmark::from_tabs(&[tab.clone()], true);
        assert!(tree.refresh_saved(OTHER, &saved, 123).unwrap().is_empty());
        let id = tree.find_url(tab.url.as_deref().unwrap()).unwrap().id;
        let previous = tree.node(id).unwrap().clone();
        let url = "https://example.test/appointments";
        tree.edit(id, "Appointments".into(), Some(url.into()))
            .unwrap();
        tree.save(&path).unwrap();
        let reopened = Bookmarks::load(&path).unwrap();
        let edited = reopened.node(id).unwrap();
        assert_eq!(
            (edited.parent, edited.index, edited.added),
            (previous.parent, previous.index, previous.added)
        );
        assert_eq!(edited.title, "Appointments");
        assert_eq!(edited.url.as_deref(), Some(url));
        assert!(!reopened.contains_url(tab.url.as_deref().unwrap()));
        let restored = reopened.restore_tabs(&[id], true);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].url.as_deref(), Some(url));
        assert_eq!(restored[0].details, tab.details);
    }

    #[test]
    fn round_trip_preserves_parent_pages_nested_groups_order_and_duplicate_urls() {
        let mut tree = Bookmarks::default();
        let mut tabs = vec![
            page(10, None, "alpha"),
            page(11, Some(10), "beta"),
            page(12, Some(11), "gamma"),
            page(13, None, "delta"),
        ];
        tabs[1].url = None;
        tabs[3].url = tabs[0].url.clone();
        let saved = SavedBookmark::from_tabs(&tabs, true);
        tree.insert_saved(OTHER, &saved, 10).unwrap();
        let ids: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
        let restored = tree.restore_tabs(&ids, true);
        let positions: HashMap<_, _> = restored
            .iter()
            .zip(10..)
            .map(|(tab, id)| (tab.id, id))
            .collect();
        let translated: Vec<_> = restored
            .into_iter()
            .map(|tab| TabBookmark {
                id: positions[&tab.id],
                parent: tab.parent.map(|id| positions[&id]),
                ..tab
            })
            .collect();
        assert_eq!(translated, tabs);
        assert_eq!(tree.restore_tabs(&ids, false).len(), 3);
        assert_eq!(SavedBookmark::from_tabs(&tabs, false).len(), 3);
    }

    #[test]
    fn saved_branches_keep_their_order_on_both_sides_of_an_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut base = Bookmarks::default();
        let siblings = [
            page(1, None, "left"),
            page(2, None, "anchor"),
            page(3, None, "right"),
        ];
        base.insert_saved(OTHER, &SavedBookmark::from_tabs(&siblings, true), 1)
            .unwrap();
        let anchor = base.children(OTHER)[1].id;
        let mut folder = page(4, None, "group");
        folder.url = None;
        let batch = SavedBookmark::from_tabs(
            &[folder, page(5, Some(4), "child"), page(6, None, "last")],
            true,
        );
        for (target, expected) in [
            (
                Drop::Before(anchor),
                ["left", "group", "last", "anchor", "right"],
            ),
            (
                Drop::After(anchor),
                ["left", "anchor", "group", "last", "right"],
            ),
        ] {
            let mut tree = base.clone();
            tree.insert_saved_at(target, &batch, 2).unwrap();
            tree.save(&path).unwrap();
            let reopened = Bookmarks::load(&path).unwrap();
            let rows = reopened.children(OTHER);
            assert_eq!(
                rows.iter()
                    .map(|node| node.title.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            let group = rows.iter().find(|node| node.title == "group").unwrap();
            let children = reopened.children(group.id);
            assert_eq!(children.len(), 1);
            assert_eq!(children[0].title, "child");
        }
    }

    #[test]
    fn inserting_at_anchor_leaves_appended_rows_at_end_on_partial_failure() {
        let mut tree = Bookmarks::default();
        let roots = SavedBookmark::from_tabs(
            &[
                page(1, None, "left"),
                page(2, None, "anchor"),
                page(3, None, "right"),
            ],
            false,
        );
        tree.insert_saved(OTHER, &roots, 1).unwrap();
        let anchor = tree.children(OTHER)[1].id;
        let entries = [
            SavedBookmark::link("valid".into(), "https://example.test/valid".into()),
            SavedBookmark::link("invalid".into(), "invalid URL".into()),
        ];
        assert!(
            tree.insert_saved_at(Drop::Before(anchor), &entries, 2)
                .is_err()
        );
        assert_eq!(
            tree.children(OTHER)
                .iter()
                .map(|node| node.title.as_str())
                .collect::<Vec<_>>(),
            ["left", "anchor", "right", "valid"]
        );
        let before = tree
            .children(OTHER)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        tree.insert_saved_at(Drop::After(anchor), &[], 2).unwrap();
        assert_eq!(
            tree.insert_saved_at(Drop::Before(999), &[], 2)
                .unwrap_err()
                .to_string(),
            "bookmark is missing or is a root"
        );
        assert_eq!(
            tree.children(OTHER)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>(),
            before
        );
        tree.validate().unwrap();
    }

    #[test]
    fn appending_saved_entries_preserves_indices_and_partial_failure() {
        let mut tree = Bookmarks::default();
        let existing = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "existing".into(),
                Some("https://existing.test".into()),
                1,
            )
            .unwrap();
        let mut group = page(10, None, "group");
        group.url = None;
        let mut child = page(11, Some(10), "child");
        child.details = Some(TabBookmarkDetails {
            pinned: true,
            ..Default::default()
        });
        let mut entries = SavedBookmark::from_tabs(&[group, child, page(12, None, "last")], true);
        entries.push(SavedBookmark::link("invalid".into(), "not a URL".into()));
        assert!(tree.insert_saved(OTHER, &entries, 2).is_err());
        let roots = tree.children(OTHER);
        assert_eq!(
            roots
                .iter()
                .map(|node| (node.id, node.index, node.title.as_str()))
                .collect::<Vec<_>>(),
            [
                (existing, 0, "existing"),
                (existing + 1, 1, "group"),
                (existing + 3, 2, "last")
            ]
        );
        let child = tree.children(existing + 1)[0];
        assert_eq!((child.id, child.index, child.added), (existing + 2, 0, 2));
        assert!(child.tab.as_ref().unwrap().pinned);
        let next = tree
            .insert(OTHER, Kind::Folder, "next".into(), None, 3)
            .unwrap();
        assert_eq!(next, existing + 4);
        tree.validate().unwrap();
    }

    #[test]
    fn saving_new_nested_folders_keeps_partial_children_on_error() {
        let mut outer = page(20, None, "outer");
        outer.url = None;
        let mut inner = page(21, Some(20), "inner");
        inner.url = None;
        let mut entries =
            SavedBookmark::from_tabs(&[outer, inner, page(22, Some(21), "kept")], true);
        entries[0].children[0]
            .children
            .push(SavedBookmark::link("bad".into(), "invalid".into()));
        for refresh in [false, true] {
            let mut tree = Bookmarks::default();
            let old = tree
                .insert(OTHER, Kind::Folder, "old".into(), None, 1)
                .unwrap();
            let result = if refresh {
                tree.refresh_saved(OTHER, &entries, 2).map(|_| ())
            } else {
                tree.insert_saved(OTHER, &entries, 2)
            };
            assert!(result.is_err());
            let roots = tree.children(OTHER);
            assert_eq!(
                (roots[0].id, roots[1].id, roots[1].title.as_str()),
                (old, old + 1, "outer")
            );
            let inner = tree.children(old + 1);
            assert_eq!(
                (inner[0].id, inner[0].index, inner[0].title.as_str()),
                (old + 2, 0, "inner")
            );
            let kept = tree.children(old + 2);
            assert_eq!(kept.len(), 1);
            assert_eq!(
                (kept[0].id, kept[0].index, kept[0].title.as_str()),
                (old + 3, 0, "kept")
            );
            tree.validate().unwrap();
        }
    }

    #[test]
    fn snapshot_distinguishes_a_parent_page_from_a_same_title_child() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tabs = [
            page(10, None, "Shared"),
            page(11, Some(10), "First"),
            page(12, Some(10), "Last"),
            page(13, None, "Shared"),
            page(14, Some(13), "Shared"),
            page(15, Some(13), "Last"),
        ];
        tabs[1].title = "Shared".into();
        tabs[3].url = None;
        let mut tree = Bookmarks::default();
        let entries = SavedBookmark::from_tabs(&tabs, true);
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        tree.save(&path).unwrap();

        let reopened = Bookmarks::load(&path).unwrap();
        let roots: Vec<_> = reopened
            .children(OTHER)
            .iter()
            .map(|node| node.id)
            .collect();
        let restored = reopened.restore_tabs(&roots, true);
        let rows: Vec<_> = restored
            .iter()
            .map(|tab| (tab.parent, tab.title.as_str(), tab.url.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                (None, "Shared", Some("https://example.test/Shared")),
                (Some(roots[0]), "Shared", Some("https://example.test/First")),
                (Some(roots[0]), "Last", Some("https://example.test/Last")),
                (None, "Shared", None),
                (
                    Some(roots[1]),
                    "Shared",
                    Some("https://example.test/Shared")
                ),
                (Some(roots[1]), "Last", Some("https://example.test/Last")),
            ]
        );
    }

    #[test]
    fn folder_path_preserves_deep_ancestry_after_a_move() {
        let mut tree = Bookmarks::default();
        let mut path = vec![OTHER];
        for index in 0..40 {
            let parent = *path.last().unwrap();
            path.push(
                tree.insert(parent, Kind::Folder, format!("Folder {index}"), None, 1)
                    .unwrap(),
            );
        }
        let leaf = *path.last().unwrap();
        assert_eq!(
            tree.folder_path(leaf),
            path.iter().rev().copied().collect::<Vec<_>>()
        );
        tree.move_to(path[20], Drop::Inside(OTHER)).unwrap();
        let expected: Vec<_> = path[20..].iter().rev().copied().chain([OTHER]).collect();
        assert_eq!(tree.folder_path(leaf), expected);
        assert_eq!(tree.folder_path(OTHER), [OTHER]);
        let link = tree
            .insert(
                leaf,
                Kind::Bookmark,
                "Page".into(),
                Some("https://example.test/page".into()),
                2,
            )
            .unwrap();
        assert!(tree.folder_path(link).is_empty());
        assert!(tree.folder_path(999).is_empty());
    }

    #[test]
    fn single_selection_only_expands_a_folder_when_requested() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Maps".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                folder,
                Kind::Bookmark,
                "Atlas".into(),
                Some("https://example.test/map".into()),
                2,
            )
            .unwrap();
        let separator = tree
            .insert(folder, Kind::Separator, String::new(), None, 3)
            .unwrap();
        let selected = |ids: &[u64], descendants| {
            tree.ordered_selection(ids, descendants)
                .into_iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(&[folder], false), [folder]);
        assert_eq!(selected(&[folder], true), [folder, link, separator]);
        assert_eq!(selected(&[link], true), [link]);
        assert_eq!(selected(&[separator], true), [separator]);
        assert!(selected(&[999], true).is_empty());
        assert!(selected(&[], true).is_empty());
    }

    #[test]
    fn selection_across_fixed_roots_follows_display_order() {
        use super::super::{MENU, TOOLBAR};

        let mut tree = Bookmarks::default();
        let [other, menu, toolbar] = [OTHER, MENU, TOOLBAR].map(|root| {
            tree.insert(root, Kind::Folder, format!("Folder {root}"), None, 1)
                .unwrap()
        });
        let nested = tree
            .insert(toolbar, Kind::Separator, String::new(), None, 2)
            .unwrap();
        let moved = tree
            .insert(OTHER, Kind::Folder, "Moved".into(), None, 3)
            .unwrap();
        tree.move_to(moved, Drop::Before(toolbar)).unwrap();
        let requested = [other, menu, toolbar, TOOLBAR, moved, toolbar, 999];
        let selected = |descendants| {
            tree.ordered_selection(&requested, descendants)
                .into_iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(false), [TOOLBAR, moved, toolbar, menu, other]);
        assert_eq!(
            selected(true),
            [TOOLBAR, moved, toolbar, nested, menu, other]
        );
    }

    #[test]
    fn scoped_selection_visits_moved_descendants_in_display_order() {
        let mut tree = Bookmarks::default();
        let early = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "early".into(),
                Some("https://example.test/early".into()),
                1,
            )
            .unwrap();
        let folder = tree
            .insert(OTHER, Kind::Folder, "scope".into(), None, 1)
            .unwrap();
        let child = tree
            .insert(
                folder,
                Kind::Bookmark,
                "child".into(),
                Some("https://example.test/child".into()),
                1,
            )
            .unwrap();
        let other = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "other".into(),
                Some("https://example.test/other".into()),
                1,
            )
            .unwrap();
        tree.move_to(early, Drop::Inside(folder)).unwrap();
        tree.move_to(other, Drop::Before(folder)).unwrap();
        let ids = |selected: &[u64]| {
            tree.ordered_selection(selected, true)
                .iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&[folder]), [folder, child, early]);
        assert_eq!(ids(&[OTHER]), [OTHER, other, folder, child, early]);
        assert_eq!(ids(&[folder, other, early]), [other, folder, child, early]);
        assert_eq!(ids(&[early, folder, folder, 999]), [folder, child, early]);
        let visits = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            tree.count_matching_links(Some(folder), |node| {
                visits.borrow_mut().push(node.id);
                true
            }),
            2
        );
        assert_eq!(visits.into_inner(), [child, early]);
    }

    #[test]
    fn scoped_link_counts_handle_link_separator_empty_and_missing_roots() {
        let mut tree = Bookmarks::default();
        let entries =
            SavedBookmark::from_tabs(&[page(1, None, "first"), page(2, None, "second")], false);
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let first = tree.children(OTHER)[0].id;
        let sep = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 1)
            .unwrap();
        let empty = tree
            .insert(OTHER, Kind::Folder, "empty".into(), None, 1)
            .unwrap();
        assert_eq!(
            tree.count_matching_links(Some(first), |node| node.title == "first"),
            1
        );
        assert_eq!(tree.count_matching_links(Some(first), |_| false), 0);
        for root in [sep, empty, 999] {
            assert_eq!(
                tree.count_matching_links(Some(root), |_| panic!("not a link")),
                0
            );
        }
        assert_eq!(tree.count_matching_links(Some(OTHER), |_| true), 2);
        assert_eq!(tree.count_matching_links(None, |_| true), 2);
    }

    #[test]
    fn restoring_an_empty_folder_does_not_consume_a_matching_sibling() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Atlas".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "Atlas".into(),
                Some("https://example.test/map".into()),
                2,
            )
            .unwrap();
        assert!(!tree.is_folder_parent_page(folder));
        let tabs = tree.restore_tabs(&[link, folder], true);
        let rows: Vec<_> = tabs
            .iter()
            .map(|tab| (tab.id, tab.parent, tab.url.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                (folder, None, None),
                (link, None, Some("https://example.test/map"))
            ]
        );
    }

    #[test]
    fn unmarked_snapshot_keeps_legacy_behavior_without_assigning_page_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Atlas".into(), None, 1)
            .unwrap();
        let url = Some("https://example.test/map".to_owned());
        tree.insert(folder, Kind::Bookmark, "Atlas".into(), url.clone(), 2)
            .unwrap();
        tree.save(&path).unwrap();

        let loaded = Bookmarks::load(&path).unwrap();
        let restored = loaded.restore_tabs(&[folder], true);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].url, url);
        loaded.save(&path).unwrap();
        let mut reopened = Bookmarks::load(&path).unwrap();
        reopened.edit(folder, "Map".into(), None).unwrap();
        let restored = reopened.restore_tabs(&[folder], true);
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].url, None);
        assert_eq!((restored[1].parent, &restored[1].url), (Some(folder), &url));
    }

    #[test]
    fn selected_move_and_undo_keep_identity_order_and_later_insertions() {
        let mut tree = Bookmarks::default();
        let a = tree
            .insert(OTHER, Kind::Folder, "A".into(), None, 1)
            .unwrap();
        let b = tree.insert(a, Kind::Folder, "B".into(), None, 2).unwrap();
        let c = tree
            .insert(OTHER, Kind::Folder, "C".into(), None, 3)
            .unwrap();
        let d = tree
            .insert(OTHER, Kind::Folder, "D".into(), None, 4)
            .unwrap();
        assert!(tree.move_selected(&[a], Drop::Inside(b)).is_err());
        tree.move_selected(&[c, b, a], Drop::Inside(d)).unwrap();
        assert_eq!(
            tree.children(d).iter().map(|n| n.id).collect::<Vec<_>>(),
            [a, c]
        );
        let deleted = tree.delete_selected(&[c, b, a]).unwrap();
        assert_eq!(deleted.len(), 3);
        let later = tree
            .insert(d, Kind::Separator, String::new(), None, 5)
            .unwrap();
        tree.restore_deleted(&deleted).unwrap();
        assert_eq!(
            tree.children(d).iter().map(|n| n.id).collect::<Vec<_>>(),
            [a, c, later]
        );
        assert_eq!(tree.node(b).unwrap().parent, Some(a));
        tree.validate().unwrap();
    }

    #[test]
    fn moving_one_folder_preserves_its_branch_and_ignores_invalid_selections() {
        use super::super::MENU;

        let mut tree = Bookmarks::default();
        let branch = tree
            .insert(OTHER, Kind::Folder, "Branch".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(branch, Kind::Folder, "Nested".into(), None, 2)
            .unwrap();
        let leaf = tree
            .insert(nested, Kind::Separator, String::new(), None, 3)
            .unwrap();
        let before = serde_json::to_value(&tree).unwrap();
        tree.move_selected(&[OTHER], Drop::Inside(MENU)).unwrap();
        tree.move_selected(&[999], Drop::Inside(MENU)).unwrap();
        assert_eq!(serde_json::to_value(&tree).unwrap(), before);
        tree.move_selected(&[branch], Drop::Inside(MENU)).unwrap();
        assert_eq!(tree.children(MENU)[0].id, branch);
        assert_eq!(tree.children(branch)[0].id, nested);
        assert_eq!(tree.children(nested)[0].id, leaf);
        tree.validate().unwrap();
    }

    #[test]
    fn recent_bookmarks_preserve_tree_order_for_equal_timestamps_and_scoped_links() {
        use super::super::{MENU, TOOLBAR};

        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(TOOLBAR, Kind::Folder, "Folder".into(), None, 1)
            .unwrap();
        let add_link = |tree: &mut Bookmarks, parent, title: &str| {
            tree.insert(
                parent,
                Kind::Bookmark,
                title.into(),
                Some(format!("https://example.test/{title}")),
                10,
            )
            .unwrap()
        };
        let other = add_link(&mut tree, OTHER, "other");
        let nested = add_link(&mut tree, folder, "nested");
        let menu = add_link(&mut tree, MENU, "menu");
        let separator = tree
            .insert(folder, Kind::Separator, String::new(), None, 10)
            .unwrap();
        let recent = |root| {
            tree.recent(root)
                .into_iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(recent(None), [nested, menu, other]);
        assert_eq!(recent(Some(folder)), [nested]);
        assert_eq!(recent(Some(nested)), [nested]);
        assert!(recent(Some(separator)).is_empty());
        assert!(recent(Some(999)).is_empty());

        let matching = |root| {
            tree.recent_matching(root, |node| node.id != menu)
                .into_iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(matching(None), [nested, other]);
        assert_eq!(matching(Some(folder)), [nested]);
        assert_eq!(matching(Some(nested)), [nested]);
        assert!(matching(Some(menu)).is_empty());
        assert!(matching(Some(separator)).is_empty());
        assert!(matching(Some(999)).is_empty());
    }

    #[test]
    fn filtered_recent_bookmarks_sort_newest_first_and_keep_display_order_for_ties() {
        use super::super::{MENU, TOOLBAR};

        let mut tree = Bookmarks::default();
        for (parent, title, added) in [
            (OTHER, "Atlas other tie", 20),
            (TOOLBAR, "Atlas toolbar tie", 20),
            (MENU, "Excluded newest", 40),
            (MENU, "Atlas newest", 30),
            (TOOLBAR, "Atlas oldest", 10),
        ] {
            tree.insert(
                parent,
                Kind::Bookmark,
                title.into(),
                Some("https://example.test/".into()),
                added,
            )
            .unwrap();
        }

        let titles: Vec<_> = tree
            .recent_matching(None, |node| node.title.starts_with("Atlas"))
            .into_iter()
            .map(|node| node.title.as_str())
            .collect();
        assert_eq!(
            titles,
            [
                "Atlas newest",
                "Atlas toolbar tie",
                "Atlas other tie",
                "Atlas oldest"
            ]
        );
    }

    #[test]
    fn moving_multiple_selections_skips_selected_fixed_root_and_its_descendants() {
        use super::super::{MENU, TOOLBAR};

        let mut tree = Bookmarks::default();
        let kept = tree
            .insert(OTHER, Kind::Folder, "Kept".into(), None, 1)
            .unwrap();
        let leaf = tree
            .insert(kept, Kind::Separator, String::new(), None, 2)
            .unwrap();
        let moved = tree
            .insert(TOOLBAR, Kind::Folder, "Moved".into(), None, 3)
            .unwrap();
        tree.move_selected(&[leaf, moved, OTHER, kept, moved, 999], Drop::Inside(MENU))
            .unwrap();
        assert_eq!(tree.children(MENU)[0].id, moved);
        assert_eq!(tree.children(OTHER)[0].id, kept);
        assert_eq!(tree.children(kept)[0].id, leaf);
        tree.validate().unwrap();
    }

    #[test]
    fn batch_move_rejects_a_later_invalid_branch_before_moving_any_rows() {
        use super::super::TOOLBAR;

        let mut tree = Bookmarks::default();
        let valid = tree
            .insert(TOOLBAR, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let branch = tree
            .insert(OTHER, Kind::Folder, "Archive".into(), None, 2)
            .unwrap();
        let nested = tree
            .insert(branch, Kind::Folder, "Notes".into(), None, 3)
            .unwrap();
        let target = Drop::Inside(nested);
        assert!(tree.can_drop(valid, target));
        let before = serde_json::to_value(&tree).unwrap();

        assert_eq!(
            tree.move_selected(&[valid, branch], target)
                .unwrap_err()
                .to_string(),
            "cannot move a folder into its own branch"
        );
        assert_eq!(serde_json::to_value(&tree).unwrap(), before);
        tree.validate().unwrap();
    }

    #[test]
    fn move_selection_keeps_a_grandchild_inside_its_selected_branch() {
        let mut tree = Bookmarks::default();
        let [branch, separate, target] = ["Branch", "Separate", "Target"].map(|title| {
            tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                .unwrap()
        });
        let middle = tree
            .insert(branch, Kind::Folder, "Middle".into(), None, 2)
            .unwrap();
        let leaf = tree
            .insert(
                middle,
                Kind::Bookmark,
                "Leaf".into(),
                Some("https://example.test/leaf".into()),
                3,
            )
            .unwrap();
        tree.move_selected(&[leaf, separate, leaf, branch], Drop::Inside(target))
            .unwrap();
        let moved: Vec<_> = tree.children(target).iter().map(|node| node.id).collect();
        assert_eq!(moved, [branch, separate]);
        assert_eq!(tree.children(branch)[0].id, middle);
        assert_eq!(tree.children(middle)[0].id, leaf);
    }

    #[test]
    fn undo_appends_after_surviving_siblings_when_the_original_folder_is_gone() {
        let mut tree = Bookmarks::default();
        let [original, survivor] = ["Original", "Survivor"].map(|title| {
            tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                .unwrap()
        });
        let [_, _, last] = ["First", "Second", "Last"].map(|title| {
            tree.insert(original, Kind::Folder, title.into(), None, 2)
                .unwrap()
        });
        let deleted = tree.delete_selected(&[last]).unwrap();
        tree.delete(original).unwrap();
        tree.restore_deleted(&deleted).unwrap();
        let siblings: Vec<_> = tree
            .children(OTHER)
            .into_iter()
            .map(|node| (node.id, node.index))
            .collect();
        assert_eq!(siblings, [(survivor, 0), (last, 1)]);
        tree.validate().unwrap();
    }

    #[test]
    fn undo_restores_deleted_children_inside_their_moved_parent_folder() {
        use super::super::MENU;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let destination = tree
            .insert(MENU, Kind::Folder, "Archive".into(), None, 2)
            .unwrap();
        let [first, middle, last] = ["First", "Middle", "Last"].map(|title| {
            tree.insert(
                folder,
                Kind::Bookmark,
                title.into(),
                Some(format!("https://example.test/{title}")),
                3,
            )
            .unwrap()
        });
        let first_before = tree.node(first).unwrap().clone();
        let last_before = tree.node(last).unwrap().clone();
        let deleted = tree.delete_selected(&[last, first]).unwrap();
        tree.move_to(folder, Drop::Inside(destination)).unwrap();
        tree.restore_deleted(&deleted).unwrap();
        tree.save(&path).unwrap();
        let reopened = Bookmarks::load(&path).unwrap();
        assert!(reopened.children(OTHER).is_empty());
        assert_eq!(reopened.node(folder).unwrap().parent, Some(destination));
        assert_eq!(
            reopened
                .children(folder)
                .iter()
                .map(|node| node.id)
                .collect::<Vec<_>>(),
            [first, middle, last]
        );
        assert_eq!(reopened.node(first), Some(&first_before));
        assert_eq!(reopened.node(last), Some(&last_before));
    }

    #[test]
    fn undo_one_bookmark_preserves_metadata_and_original_sibling_position() {
        let mut tree = Bookmarks::default();
        let mut saved = page(10, None, "Map");
        saved.details = Some(TabBookmarkDetails {
            pinned: true,
            custom_title: Some("Pinned map".into()),
            ..Default::default()
        });
        let entries = SavedBookmark::from_tabs(
            &[page(9, None, "First"), saved, page(11, None, "Last")],
            false,
        );
        tree.insert_saved(OTHER, &entries, 5).unwrap();
        let siblings = tree.children(OTHER);
        let (first, saved, last) = (siblings[0].id, siblings[1].id, siblings[2].id);
        tree.move_to(first, Drop::After(last)).unwrap();
        let before: Vec<_> = tree.children(OTHER).into_iter().cloned().collect();
        for invalid in [OTHER, 999] {
            assert_eq!(
                tree.delete_selected(&[invalid]).err().unwrap().to_string(),
                "bookmark is missing or is a root"
            );
        }
        let nothing = tree.delete_selected(&[]).unwrap();
        assert!(nothing.is_empty());
        let deleted = tree.delete_selected(&[saved]).unwrap();
        assert_eq!(deleted.len(), 1);
        assert!(!deleted.is_empty());
        assert_eq!(
            tree.children(OTHER)
                .iter()
                .map(|node| (node.id, node.index))
                .collect::<Vec<_>>(),
            [(last, 0), (first, 1)]
        );
        tree.restore_deleted(&deleted).unwrap();
        assert_eq!(
            tree.children(OTHER)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>(),
            before
        );
        assert_eq!(
            tree.restore_deleted(&deleted).unwrap_err().to_string(),
            "bookmark already exists"
        );
    }

    #[test]
    fn undo_one_bookmark_appends_when_its_saved_position_is_no_longer_available() {
        let mut tree = Bookmarks::default();
        let [first, removed, survivor, saved] =
            ["First", "Removed", "Survivor", "Saved"].map(|title| {
                tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                    .unwrap()
            });
        let undo = tree.delete_selected(&[saved]).unwrap();
        tree.delete_selected(&[first, removed]).unwrap();
        tree.restore_deleted(&undo).unwrap();

        let children: Vec<_> = tree
            .children(OTHER)
            .into_iter()
            .map(|node| (node.id, node.index))
            .collect();
        assert_eq!(children, [(survivor, 0), (saved, 1)]);
        tree.validate().unwrap();
    }

    #[test]
    fn undo_restores_rows_before_a_later_duplicate_error() {
        let mut tree = Bookmarks::default();
        let entries = ["A", "B", "C", "D", "E"].map(|title| {
            tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                .unwrap()
        });
        let [a, b, c, d, e] = entries;
        let deleted = tree.delete_selected(&[b, d]).unwrap();
        let last = deleted.0[1].clone();
        tree.restore_deleted(&DeletedBookmarks(vec![last])).unwrap();
        assert_eq!(
            tree.restore_deleted(&deleted).unwrap_err().to_string(),
            "bookmark already exists"
        );
        assert_eq!(
            tree.children(OTHER)
                .iter()
                .map(|node| node.id)
                .collect::<Vec<_>>(),
            [a, b, c, e, d]
        );
        tree.validate().unwrap();
    }

    #[test]
    fn batch_delete_closes_gaps_in_display_order_and_rejects_invalid_selections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|title| {
            tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                .unwrap()
        });
        tree.move_to(e, Drop::Before(b)).unwrap();
        let nested = tree
            .insert(b, Kind::Folder, "nested".into(), None, 2)
            .unwrap();
        for invalid in [OTHER, 999] {
            assert!(tree.delete_selected(&[c, invalid]).is_err());
            assert!(tree.node(c).is_some());
        }
        let deleted = tree.delete_selected(&[d, nested, b, a, b]).unwrap();
        assert_eq!(deleted.len(), 4);
        assert_eq!(
            deleted.0.iter().map(|node| node.id).collect::<Vec<_>>(),
            [a, b, nested, d]
        );
        tree.save(&path).unwrap();
        let mut reopened = Bookmarks::load(&path).unwrap();
        let siblings = |tree: &Bookmarks| {
            tree.children(OTHER)
                .iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(siblings(&reopened), [e, c]);
        assert!(reopened.node(nested).is_none());
        reopened.restore_deleted(&deleted).unwrap();
        assert_eq!(siblings(&reopened), [a, e, b, c, d]);
        assert_eq!(reopened.children(b)[0].id, nested);
    }

    #[test]
    fn copying_selection_preserves_validation_order_and_leaves_tree_unchanged() {
        let mut tree = Bookmarks::default();
        let root = tree
            .insert(OTHER, Kind::Folder, "Outer".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(root, Kind::Folder, "Nested".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "Page".into(),
                Some("https://example.test/".into()),
                1,
            )
            .unwrap();
        let snapshot = serde_json::to_vec(&tree).unwrap();
        for (ids, expected) in [
            (
                vec![link, root, nested],
                "cannot move a folder into its own branch",
            ),
            (vec![link, nested, root], "cannot drop a bookmark on itself"),
            (vec![link, 999, root], "bookmark is missing or is a root"),
            (
                vec![link, OTHER, nested],
                "bookmark is missing or is a root",
            ),
        ] {
            assert_eq!(
                tree.copy_selected(&ids, Drop::Inside(nested))
                    .unwrap_err()
                    .to_string(),
                expected
            );
            assert_eq!(serde_json::to_vec(&tree).unwrap(), snapshot);
        }
    }

    #[test]
    fn copying_within_a_reordered_folder_shifts_only_destination_siblings() {
        let mut base = Bookmarks::default();
        let entries = SavedBookmark::from_tabs(
            &[page(1, None, "a"), page(2, None, "b"), page(3, None, "c")],
            false,
        );
        base.insert_saved(OTHER, &entries, 1).unwrap();
        let rows = base.children(OTHER);
        let (a, b, c) = (rows[0].id, rows[1].id, rows[2].id);
        base.move_to(c, Drop::Before(a)).unwrap();
        let new_id = c + 1;
        for (target, expected) in [
            (Drop::Before(a), vec![c, new_id, new_id + 1, a, b]),
            (Drop::After(a), vec![c, a, new_id, new_id + 1, b]),
            (Drop::Inside(OTHER), vec![c, a, b, new_id, new_id + 1]),
        ] {
            let mut tree = base.clone();
            tree.copy_selected(&[b, c], target).unwrap();
            assert_eq!(
                tree.children(OTHER)
                    .iter()
                    .map(|node| node.id)
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(tree.node(new_id).unwrap().title, "c");
            assert_eq!(tree.node(new_id + 1).unwrap().title, "b");
            tree.validate().unwrap();
        }
    }

    #[test]
    fn copying_selected_bookmarks_keeps_originals_and_persists_new_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let dest = tree
            .insert(OTHER, Kind::Folder, "Destination".into(), None, 1)
            .unwrap();
        let anchor = tree
            .insert(dest, Kind::Folder, "Anchor".into(), None, 2)
            .unwrap();
        let mut parent = page(10, None, "Field notes");
        parent.details = Some(TabBookmarkDetails {
            folded: true,
            ..Default::default()
        });
        let child = page(11, Some(10), "Diary");
        let separate = page(12, None, "Index");
        let entries = SavedBookmark::from_tabs(&[parent, child, separate], true);
        tree.insert_saved(OTHER, &entries, 123).unwrap();
        let folder = tree.children(OTHER)[1].id;
        let leaf = tree.children(OTHER)[2].id;
        let nested = tree.children(folder)[1].id;
        let originals: Vec<_> = tree
            .ordered_selection(&[folder, leaf], true)
            .into_iter()
            .cloned()
            .collect();

        assert!(tree.copy_selected(&[folder], Drop::Inside(folder)).is_err());
        tree.copy_selected(&[leaf, nested, folder, folder], Drop::Before(anchor))
            .unwrap();
        let siblings = tree.children(dest);
        assert_eq!(
            siblings
                .iter()
                .map(|node| node.title.as_str())
                .collect::<Vec<_>>(),
            ["Field notes", "Index", "Anchor"]
        );
        let copies: Vec<_> = tree
            .ordered_selection(&[siblings[0].id, siblings[1].id], true)
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(copies.len(), originals.len());
        let original_ids: HashSet<_> = originals.iter().map(|node| node.id).collect();
        assert_eq!(
            copies
                .iter()
                .map(|node| node.id)
                .collect::<HashSet<_>>()
                .len(),
            copies.len()
        );
        for (copy, original) in copies.iter().zip(&originals) {
            assert!(!original_ids.contains(&copy.id));
            assert_eq!(copy.title, original.title);
            assert_eq!(copy.kind, original.kind);
            assert_eq!(copy.url, original.url);
            assert_eq!(copy.tab, original.tab);
            assert_eq!(copy.added, original.added);
        }
        assert_eq!(
            copies.iter().map(|node| node.parent).collect::<Vec<_>>(),
            [
                Some(dest),
                Some(copies[0].id),
                Some(copies[0].id),
                Some(dest)
            ]
        );
        tree.save(&path).unwrap();
        let reopened = Bookmarks::load(&path).unwrap();
        for node in copies.iter().chain(&originals) {
            assert_eq!(reopened.node(node.id), Some(node));
        }
    }

    #[test]
    fn rooted_recent_and_counts_ignore_other_branches_and_separators() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Rooted".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(folder, Kind::Folder, "Child".into(), None, 1)
            .unwrap();
        let root_entries =
            SavedBookmark::from_tabs(&[page(10, None, "first"), page(11, None, "third")], false);
        tree.insert_saved(nested, &root_entries, 2).unwrap();
        let third = tree.children(nested)[1].id;
        let second = SavedBookmark::from_tabs(&[page(12, None, "second")], false);
        tree.insert_saved_at(Drop::Before(third), &second, 3)
            .unwrap();
        let outside = SavedBookmark::from_tabs(&[page(13, None, "outside")], false);
        tree.insert_saved(OTHER, &outside, 5).unwrap();
        tree.insert(nested, Kind::Separator, String::new(), None, 6)
            .unwrap();
        let names: Vec<_> = tree
            .children(nested)
            .iter()
            .map(|node| node.title.as_str())
            .collect();
        assert_eq!(names, ["first", "second", "third", ""]);
        let recent: Vec<_> = tree
            .recent(Some(folder))
            .iter()
            .map(|node| node.title.as_str())
            .collect();
        assert_eq!(recent, ["second", "first", "third"]);
        assert_eq!(tree.folder_counts()[&folder], 3);
        assert_eq!(tree.folder_counts()[&OTHER], 4);
        let open = tree.open_rows(&HashSet::from(["https://example.test/third"]));
        assert_eq!(open, HashSet::from([third, nested, folder, OTHER]));
    }

    #[test]
    fn open_rows_highlights_many_distinct_nested_folders_after_ancestor_indexing() {
        let mut tree = Bookmarks::default();
        let mut expected = HashSet::from([OTHER]);
        let url = "https://example.test/shared";
        for index in 0..70 {
            let folder = tree
                .insert(OTHER, Kind::Folder, format!("Folder {index}"), None, 1)
                .unwrap();
            let inner = tree
                .insert(folder, Kind::Folder, "Nested".into(), None, 1)
                .unwrap();
            let link = tree
                .insert(inner, Kind::Bookmark, "Open".into(), Some(url.into()), 1)
                .unwrap();
            tree.insert(
                inner,
                Kind::Bookmark,
                "Closed".into(),
                Some("https://example.test/closed".into()),
                1,
            )
            .unwrap();
            expected.extend([folder, inner, link]);
        }
        assert_eq!(tree.open_rows(&HashSet::from([url])), expected);
        assert!(tree.open_rows(&HashSet::new()).is_empty());
    }

    #[test]
    fn open_rows_highlights_duplicate_links_and_their_shared_ancestors_only() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Shared".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(folder, Kind::Folder, "Nested".into(), None, 1)
            .unwrap();
        let url = "https://example.test/open";
        let links = [nested, nested, folder].map(|parent| {
            tree.insert(parent, Kind::Bookmark, "Open".into(), Some(url.into()), 2)
                .unwrap()
        });
        tree.insert(
            folder,
            Kind::Bookmark,
            "Closed".into(),
            Some("https://example.test/closed".into()),
            2,
        )
        .unwrap();
        let [first, second, third] = links;
        assert_eq!(
            tree.open_rows(&HashSet::from([url])),
            HashSet::from([OTHER, folder, nested, first, second, third])
        );
    }

    #[test]
    fn empty_bookmark_tree_has_zero_counts_for_every_fixed_root() {
        let tree = Bookmarks::default();
        let expected: HashMap<_, _> = ROOTS.iter().map(|(id, _)| (*id, 0)).collect();
        assert_eq!(tree.folder_counts(), expected);
    }

    #[test]
    fn folder_counts_follow_moved_branches_and_include_empty_folders() {
        use super::super::{MENU, TOOLBAR};

        let mut tree = Bookmarks::default();
        let branch = tree
            .insert(OTHER, Kind::Folder, "Branch".into(), None, 1)
            .unwrap();
        for title in ["First", "Second"] {
            tree.insert(
                branch,
                Kind::Bookmark,
                title.into(),
                Some("https://example.test/same".into()),
                2,
            )
            .unwrap();
        }
        let destination = tree
            .insert(MENU, Kind::Folder, "Destination".into(), None, 3)
            .unwrap();
        tree.move_to(branch, Drop::Inside(destination)).unwrap();
        tree.insert(OTHER, Kind::Separator, String::new(), None, 4)
            .unwrap();
        let expected = HashMap::from([
            (TOOLBAR, 0),
            (MENU, 2),
            (OTHER, 0),
            (branch, 2),
            (destination, 2),
        ]);
        assert_eq!(tree.folder_counts(), expected);

        let deleted = tree.delete_selected(&[branch]).unwrap();
        assert_eq!(
            tree.folder_counts(),
            HashMap::from([(TOOLBAR, 0), (MENU, 0), (OTHER, 0), (destination, 0)])
        );
        tree.restore_deleted(&deleted).unwrap();
        assert_eq!(tree.folder_counts(), expected);
    }

    #[test]
    fn folder_counts_include_empty_nested_folders_and_earlier_stored_children() {
        let mut tree = Bookmarks::default();
        let early = tree
            .insert(OTHER, Kind::Folder, "early".into(), None, 1)
            .unwrap();
        let late = tree
            .insert(OTHER, Kind::Folder, "late".into(), None, 1)
            .unwrap();
        let empty = tree
            .insert(early, Kind::Folder, "empty".into(), None, 1)
            .unwrap();
        tree.insert(
            early,
            Kind::Bookmark,
            "leaf".into(),
            Some("https://example.test/leaf".into()),
            1,
        )
        .unwrap();
        tree.move_to(early, Drop::Inside(late)).unwrap();
        assert_eq!(
            tree.folder_counts(),
            HashMap::from([
                (ROOTS[0].0, 0),
                (ROOTS[1].0, 0),
                (OTHER, 1),
                (early, 1),
                (late, 1),
                (empty, 0)
            ])
        );
        tree.validate().unwrap();
    }

    #[test]
    fn folder_picker_preserves_display_order_depth_and_branch_exclusions() {
        let mut tree = Bookmarks::default();
        let [first, hidden, last] = ["First", "Hidden", "Last"].map(|title| {
            tree.insert(OTHER, Kind::Folder, title.into(), None, 1)
                .unwrap()
        });
        tree.move_to(last, Drop::Before(first)).unwrap();
        tree.insert(hidden, Kind::Folder, "Invisible".into(), None, 2)
            .unwrap();
        tree.insert(
            last,
            Kind::Bookmark,
            "Leaf".into(),
            Some("https://example.test/".into()),
            3,
        )
        .unwrap();
        let nested = tree
            .insert(last, Kind::Folder, "Nested".into(), None, 4)
            .unwrap();
        let rows: Vec<_> = tree
            .folders(&[hidden, super::super::MENU])
            .into_iter()
            .map(|(folder, depth)| (folder.id, depth))
            .collect();
        assert_eq!(
            rows,
            [
                (super::super::TOOLBAR, 0),
                (OTHER, 0),
                (last, 1),
                (nested, 2),
                (first, 1)
            ]
        );
    }

    #[test]
    fn empty_refresh_reports_unused_rows_in_display_order_without_changing_the_tree() {
        let mut tree = Bookmarks::default();
        let entries = ["First", "Second", "Third"]
            .map(|title| SavedBookmark::link(title.into(), "https://example.test/page".into()));
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let ids: Vec<_> = tree
            .children(OTHER)
            .into_iter()
            .map(|node| node.id)
            .collect();
        tree.move_to(ids[2], Drop::Before(ids[0])).unwrap();
        let before = serde_json::to_vec(&tree).unwrap();

        assert_eq!(
            tree.refresh_saved(OTHER, &[], 2).unwrap(),
            [ids[2], ids[0], ids[1]]
        );
        assert_eq!(serde_json::to_vec(&tree).unwrap(), before);
    }

    #[test]
    fn refresh_distinguishes_bookmarks_with_identical_urls_and_different_titles() {
        let mut tree = Bookmarks::default();
        let url = "https://example.test/map";
        let entries =
            ["Map", "Saved map"].map(|title| SavedBookmark::link(title.into(), url.into()));
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let original: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
        let refreshed = [
            entries[1].clone(),
            SavedBookmark::link("New map".into(), url.into()),
        ];
        let unused = tree.refresh_saved(OTHER, &refreshed, 2).unwrap();
        assert_eq!(unused, [original[0]]);
        let rows = tree.children(OTHER);
        assert_eq!(
            rows.iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["Saved map", "New map", "Map"]
        );
        assert_eq!(rows[0].id, original[1]);
        assert_ne!(rows[1].id, original[0]);
        assert_ne!(rows[1].id, original[1]);
        assert_eq!(rows[2].id, original[0]);
        assert!(rows.iter().all(|row| row.url.as_deref() == Some(url)));
        tree.validate().unwrap();
    }

    #[test]
    fn refresh_reuses_duplicate_links_in_display_order() {
        let mut tree = Bookmarks::default();
        let duplicate = SavedBookmark::link("Map".into(), "https://example.test/map".into());
        let other = SavedBookmark::link("Map".into(), "https://example.test/other".into());
        let entries = [
            duplicate.clone(),
            other.clone(),
            duplicate.clone(),
            duplicate.clone(),
        ];
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let ids: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
        tree.move_to(ids[3], Drop::Before(ids[0])).unwrap();
        let new = SavedBookmark::link("New".into(), "https://example.test/new".into());
        let unused = tree
            .refresh_saved(OTHER, &[duplicate.clone(), new, duplicate], 2)
            .unwrap();
        assert_eq!(unused, [ids[1], ids[2]]);
        let refreshed: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
        assert_eq!(refreshed, [ids[3], ids[3] + 1, ids[0], ids[1], ids[2]]);
        tree.validate().unwrap();
    }

    #[test]
    fn refresh_updates_reused_metadata_and_keeps_positions_after_nested_appends() {
        let mut tree = Bookmarks::default();
        let duplicate = SavedBookmark::link("Map".into(), "https://example.test/map".into());
        tree.insert_saved(OTHER, std::slice::from_ref(&duplicate), 1)
            .unwrap();
        tree.insert_saved(OTHER, std::slice::from_ref(&duplicate), 2)
            .unwrap();
        let ids: Vec<_> = tree.children(OTHER).iter().map(|node| node.id).collect();
        tree.move_to(ids[1], Drop::Before(ids[0])).unwrap();
        let mut pinned = duplicate.clone();
        pinned.details = Some(TabBookmarkDetails {
            pinned: true,
            ..Default::default()
        });
        let mut group = page(100, None, "group");
        group.url = None;
        let mut entries = vec![pinned.clone()];
        entries.extend(SavedBookmark::from_tabs(
            &[group, page(101, Some(100), "child")],
            true,
        ));
        entries.push(duplicate.clone());
        entries.push(SavedBookmark::link("invalid".into(), "not a URL".into()));
        assert!(tree.refresh_saved(OTHER, &entries, 3).is_err());
        let children = tree.children(OTHER);
        assert_eq!(
            children
                .iter()
                .map(|node| (node.id, node.added))
                .collect::<Vec<_>>(),
            [(ids[1], 2), (ids[0], 1), (ids[1] + 1, 3)]
        );
        assert_eq!(children[0].tab, pinned.details);
        assert_eq!(children[1].tab, duplicate.details);
        assert_eq!(tree.children(children[2].id)[0].title, "child");
        entries.pop();
        assert!(tree.refresh_saved(OTHER, &entries, 4).unwrap().is_empty());
        let children = tree.children(OTHER);
        assert_eq!(
            children.iter().map(|node| node.id).collect::<Vec<_>>(),
            [ids[1], ids[1] + 1, ids[0]]
        );
        tree.validate().unwrap();
    }

    #[test]
    fn an_empty_group_tab_becomes_an_empty_folder() {
        let group = TabBookmark {
            url: None,
            ..page(1, None, "Reading")
        };
        let saved = SavedBookmark::from_tabs(&[group], true);
        assert_eq!(saved.len(), 1);
        assert_eq!(
            (saved[0].kind, saved[0].title.as_str(), saved[0].folder_only),
            (Kind::Folder, "Reading", true)
        );
        assert!(saved[0].children.is_empty());
    }

    #[test]
    fn only_a_first_same_title_link_is_a_folders_own_page() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Docs".into(), None, 1)
            .unwrap();
        let link = |tree: &mut Bookmarks, title: &str, at| {
            let url = Some(format!("https://example.test/{title}"));
            tree.insert(folder, Kind::Bookmark, title.into(), url, at)
                .unwrap()
        };
        let other = link(&mut tree, "Other", 2);
        let page = link(&mut tree, "Docs", 3);
        assert!(!tree.is_folder_parent_page(folder));
        tree.move_to(page, Drop::Before(other)).unwrap();
        assert!(tree.is_folder_parent_page(folder));
    }

    #[test]
    fn refresh_reuses_same_name_folders_and_their_children_in_display_order() {
        let folder = |id| TabBookmark {
            url: None,
            ..page(id, None, "Shared")
        };
        let mut tree = Bookmarks::default();
        let original = SavedBookmark::from_tabs(
            &[
                folder(1),
                page(2, Some(1), "first"),
                folder(3),
                page(4, Some(3), "second"),
            ],
            true,
        );
        tree.insert_saved(OTHER, &original, 1).unwrap();
        let folders = tree.children(OTHER);
        let (first, second) = (folders[0].id, folders[1].id);
        let first_child = tree.children(first)[0].id;
        let second_child = tree.children(second)[0].id;
        tree.move_to(second, Drop::Before(first)).unwrap();

        let updated = SavedBookmark::from_tabs(
            &[
                folder(5),
                page(6, Some(5), "second"),
                folder(7),
                page(8, Some(7), "first"),
            ],
            true,
        );
        assert!(tree.refresh_saved(OTHER, &updated, 2).unwrap().is_empty());
        let ids = |parent| {
            tree.children(parent)
                .into_iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(OTHER), [second, first]);
        assert_eq!(ids(first), [first_child]);
        assert_eq!(ids(second), [second_child]);
        tree.validate().unwrap();
    }

    #[test]
    fn refreshing_matched_folders_reports_unused_children_in_refresh_order() {
        let mut left = page(10, None, "left");
        left.url = None;
        let mut right = page(20, None, "right");
        right.url = None;
        let entries = SavedBookmark::from_tabs(
            &[
                left.clone(),
                page(11, Some(10), "old left"),
                page(12, Some(10), "keep left"),
                right.clone(),
                page(21, Some(20), "old right"),
                page(22, Some(20), "keep right"),
                page(30, None, "old root"),
            ],
            true,
        );
        let mut tree = Bookmarks::default();
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let roots = tree.children(OTHER);
        let (left_id, right_id, old_root) = (roots[0].id, roots[1].id, roots[2].id);
        let (old_left, keep_left) = (tree.children(left_id)[0].id, tree.children(left_id)[1].id);
        let (old_right, keep_right) =
            (tree.children(right_id)[0].id, tree.children(right_id)[1].id);
        let updated = SavedBookmark::from_tabs(
            &[
                right,
                page(22, Some(20), "keep right"),
                page(23, Some(20), "new right"),
                left,
                page(12, Some(10), "keep left"),
            ],
            true,
        );
        for added in [2, 3] {
            assert_eq!(
                tree.refresh_saved(OTHER, &updated, added).unwrap(),
                [old_right, old_left, old_root]
            );
        }
        let ids = |tree: &Bookmarks, parent| {
            tree.children(parent)
                .iter()
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&tree, OTHER), [right_id, left_id, old_root]);
        assert_eq!(ids(&tree, left_id), [keep_left, old_left]);
        assert_eq!(ids(&tree, right_id), [keep_right, old_root + 1, old_right]);
        tree.validate().unwrap();
    }

    #[test]
    fn refreshing_keeps_matched_ids_and_reports_only_unused_rows() {
        let mut tree = Bookmarks::default();
        let entries =
            SavedBookmark::from_tabs(&[page(1, None, "keep"), page(2, None, "old")], true);
        tree.insert_saved(OTHER, &entries, 1).unwrap();
        let children = tree.children(OTHER);
        let (keep, old) = (children[0].id, children[1].id);
        let updated =
            SavedBookmark::from_tabs(&[page(2, None, "new"), page(1, None, "keep")], true);
        assert_eq!(tree.refresh_saved(OTHER, &updated, 2).unwrap(), [old]);
        assert_eq!(tree.children(OTHER)[1].id, keep);
        assert_eq!(tree.children(OTHER)[2].id, old);
        assert_eq!(tree.recent(Some(OTHER))[0].title, "new");
    }
}
