use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{BookmarkId, Bookmarks};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BookmarkViewKey {
    All,
    Panel(usize),
    Subpanel(usize),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BookmarkFolds {
    pub collapsed: bool,
    pub exceptions: BTreeSet<BookmarkId>,
}

impl BookmarkFolds {
    pub fn default_for_root(root: Option<BookmarkId>) -> Self {
        Self {
            collapsed: root.is_some(),
            exceptions: BTreeSet::new(),
        }
    }

    pub fn is_folded(&self, id: BookmarkId) -> bool {
        self.collapsed != self.exceptions.contains(&id)
    }

    pub fn toggle(&mut self, id: BookmarkId) {
        if !self.exceptions.remove(&id) {
            self.exceptions.insert(id);
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct ViewFolds {
    key: BookmarkViewKey,
    folds: BookmarkFolds,
}

impl Bookmarks {
    pub fn folds(&self, key: BookmarkViewKey) -> Option<&BookmarkFolds> {
        self.folds
            .iter()
            .find(|view| view.key == key)
            .map(|view| &view.folds)
    }

    pub fn set_folds(&mut self, key: BookmarkViewKey, folds: BookmarkFolds) {
        if let Some(view) = self.folds.iter_mut().find(|view| view.key == key) {
            view.folds = folds;
        } else {
            self.folds.push(ViewFolds { key, folds });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BookmarkFolds, BookmarkViewKey};
    use crate::bookmarks::{Bookmarks, Kind, OTHER};

    #[test]
    fn toggling_twice_restores_the_default_for_each_root_policy() {
        let mut tree = Bookmarks::default();
        let research = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 42)
            .unwrap();
        let recipes = tree
            .insert(OTHER, Kind::Folder, "Recipes".into(), None, 43)
            .unwrap();

        for (root, default_folded) in [(None, false), (Some(OTHER), true)] {
            let mut folds = BookmarkFolds::default_for_root(root);
            assert_eq!(folds.is_folded(research), default_folded);
            assert_eq!(folds.is_folded(recipes), default_folded);

            folds.toggle(research);
            assert_eq!(folds.is_folded(research), !default_folded);
            assert_eq!(folds.is_folded(recipes), default_folded);

            folds.toggle(research);
            assert_eq!(folds.is_folded(research), default_folded);
            assert_eq!(folds.is_folded(recipes), default_folded);
        }
    }

    #[test]
    fn independent_folder_states_survive_reopening_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 42)
            .unwrap();
        let mut all = BookmarkFolds {
            collapsed: false,
            exceptions: Default::default(),
        };
        all.toggle(folder);
        let mut named = BookmarkFolds {
            collapsed: true,
            exceptions: Default::default(),
        };
        let panel = BookmarkViewKey::Panel(7);
        let subpanel = BookmarkViewKey::Subpanel(7);
        tree.set_folds(BookmarkViewKey::All, all);
        tree.set_folds(panel, named.clone());
        tree.set_folds(subpanel, named.clone());
        tree.save(&path).unwrap();

        let mut reopened = Bookmarks::load(&path).unwrap();
        assert!(reopened.folds(subpanel).unwrap().is_folded(folder));
        named.toggle(folder);
        reopened.set_folds(subpanel, named);
        reopened.save(&path).unwrap();

        let reopened = Bookmarks::load(&path).unwrap();
        let is_folded = |key| reopened.folds(key).unwrap().is_folded(folder);
        assert!(is_folded(BookmarkViewKey::All));
        assert!(is_folded(panel));
        assert!(!is_folded(subpanel));
        assert!(reopened.folds(BookmarkViewKey::Subpanel(8)).is_none());
    }
}
