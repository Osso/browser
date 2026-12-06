use super::{PrefEntry, boolean, choice, integer, text};

pub(super) const ENTRIES: &[PrefEntry] = &[
    boolean(
        "snapshots.notify",
        true,
        "Show a notice when a snapshot is saved.",
    ),
    integer(
        "snapshots.interval",
        0,
        0,
        i32::MAX as i64,
        "Automatic snapshot interval; 0 disables automatic capture.",
    ),
    choice(
        "snapshots.interval_unit",
        "min",
        &["min", "hr", "day"],
        "Automatic snapshot interval unit.",
    ),
    integer(
        "snapshots.limit",
        0,
        0,
        i32::MAX as i64,
        "Snapshot retention limit; 0 keeps all snapshots.",
    ),
    choice(
        "snapshots.limit_unit",
        "snap",
        &["snap", "kb", "day"],
        "Keep snapshots by count, total KiB, or age in days.",
    ),
    boolean(
        "snapshots.auto_export",
        false,
        "Export new snapshots to Downloads automatically.",
    ),
    choice(
        "snapshots.export_type",
        "json",
        &["json", "md", "both"],
        "Automatic export format.",
    ),
    text(
        "snapshots.export_path",
        "Sidebery/snapshot-%Y.%M.%D-%h.%m.%s",
        "Path under Downloads without an extension. Use %Y, %M, %D, %h, %m and %s for the date and time.",
    ),
    boolean(
        "snapshots.markdown_full_tree",
        false,
        "Indent window and panel headings as part of the Markdown tree.",
    ),
];
