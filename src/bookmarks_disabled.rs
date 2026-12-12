//! Bookmark types without the `bookmarks` feature: only the IDs the panel
//! layout persists, so a shared `prefs.toml` still loads. No tree is read,
//! written, or shown.

pub type BookmarkId = u64;
