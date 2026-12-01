use super::{PrefEntry, PrefKind, PrefValueRef};

pub(super) const ENTRIES: &[PrefEntry] = &[
    boolean(
        "snapshots.notify",
        true,
        "Show a notice when a snapshot is saved.",
    ),
    number(
        "snapshots.interval",
        "Automatic snapshot interval; 0 disables automatic capture.",
    ),
    choice(
        "snapshots.interval_unit",
        &["min", "hr", "day"],
        "Automatic snapshot interval unit.",
    ),
    number(
        "snapshots.limit",
        "Snapshot retention limit; 0 keeps all snapshots.",
    ),
    choice(
        "snapshots.limit_unit",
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
        &["json", "md", "both"],
        "Automatic export format.",
    ),
    PrefEntry {
        name: "snapshots.export_path",
        kind: PrefKind::String,
        default: PrefValueRef::Str("Sidebery/snapshot-%Y.%M.%D-%h.%m.%s"),
        description: "Path under Downloads without an extension. Use %Y, %M, %D, %h, %m and %s for the date and time.",
    },
    boolean(
        "snapshots.markdown_full_tree",
        false,
        "Indent window and panel headings as part of the Markdown tree.",
    ),
];

const fn boolean(name: &'static str, default: bool, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(default),
        description,
    }
}

const fn number(name: &'static str, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Int {
            min: 0,
            max: i32::MAX as i64,
        },
        default: PrefValueRef::Int(0),
        description,
    }
}

const fn choice(
    name: &'static str,
    values: &'static [&str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(values),
        default: PrefValueRef::Str(values[0]),
        description,
    }
}
