//! The desktop identity and profile directory name, shared with the import examples.

/// Desktop app ID and profile directory name. A build without every default feature would
/// rewrite the full profile without that feature's data, so it is the separate agent build.
#[cfg(all(
    feature = "bookmarks",
    feature = "containers",
    feature = "history",
    feature = "panels"
))]
pub const APP_ID: &str = "browser";
#[cfg(not(all(
    feature = "bookmarks",
    feature = "containers",
    feature = "history",
    feature = "panels"
)))]
pub const APP_ID: &str = "browser-agent";
