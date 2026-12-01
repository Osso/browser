use super::{Action, BookmarkOpen, MenuPage};
use crate::bookmarks::Kind;
pub(super) use crate::browser::style::icon::{CLOCK, PLUS, RELOAD, SETTINGS, TRASH, UNLOAD, WEB};

pub(super) const ADD_PANEL: &[u8] = include_bytes!("../../../assets/icons/add-tabs-panel.svg");
pub(super) const BOOKMARKS: &[u8] = include_bytes!("../../../assets/icons/bookmarks.svg");
pub(super) const CLIPBOARD: &[u8] = include_bytes!("../../../assets/icons/clipboard.svg");
pub(super) const COLLAPSE: &[u8] = include_bytes!("../../../assets/icons/collapse-all.svg");
pub(super) const FOLDER: &[u8] = include_bytes!("../../../assets/icons/archive.svg");
pub(super) const PRIVATE: &[u8] = include_bytes!("../../../assets/icons/lock.svg");
pub(super) const TABS: &[u8] = include_bytes!("../../../assets/icons/tabs.svg");
pub(super) const TREE: &[u8] = include_bytes!("../../../assets/icons/tree.svg");
const CONTAINER: &[u8] = include_bytes!("../../../assets/icons/fingerprint.svg");
const TEMPLATE: &[u8] = include_bytes!("../../../assets/icons/code.svg");

impl Action {
    pub(super) fn icon(&self) -> Option<&'static [u8]> {
        Some(match self {
            Self::Menu(page) => return page.icon(),
            Self::Open(BookmarkOpen::PrivateWindow) => PRIVATE,
            Self::Open(BookmarkOpen::Container(_)) => CONTAINER,
            Self::Open(_) => WEB,
            Self::Sort(..) => TREE,
            Self::Create(Kind::Folder) | Self::Move(_) => FOLDER,
            Self::Create(_) => PLUS,
            Self::Edit | Self::EditLayout => SETTINGS,
            Self::Copy(_) | Self::Paste => CLIPBOARD,
            Self::CopyTemplate(_) => TEMPLATE,
            Self::OpenInNewPanel => ADD_PANEL,
            Self::OpenAsBookmarksPanel => BOOKMARKS,
            Self::OpenAsTabsPanel | Self::OpenAsTabsPanelDirectly => TABS,
            Self::Collapse => COLLAPSE,
            Self::Delete => TRASH,
        })
    }
}

impl MenuPage {
    fn icon(self) -> Option<&'static [u8]> {
        Some(match self {
            Self::Layout(_) => return None,
            Self::Panels(_) => TABS,
            Self::Containers(_) => CONTAINER,
            Self::Move(_) => FOLDER,
            Self::Templates(_) => TEMPLATE,
        })
    }
}
