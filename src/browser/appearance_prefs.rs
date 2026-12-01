//! Preference entries for the sidebar appearance and tab adornments.

use super::{PrefEntry, PrefKind, PrefValueRef};

#[path = "config_backup.rs"]
mod backup;

const fn boolean(name: &'static str, default: bool, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(default),
        description,
    }
}

const fn integer(
    name: &'static str,
    default: i64,
    min: i64,
    max: i64,
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Int { min, max },
        default: PrefValueRef::Int(default),
        description,
    }
}

const fn text(name: &'static str, default: &'static str, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::String,
        default: PrefValueRef::Str(default),
        description,
    }
}

const fn choice(
    name: &'static str,
    default: &'static str,
    values: &'static [&'static str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(values),
        default: PrefValueRef::Str(default),
        description,
    }
}

pub(super) const ENTRIES: &[PrefEntry] = &[
    boolean(
        "sidebar.show_scrollbar",
        false,
        "Show a scrollbar when the sidebar tab list overflows.",
    ),
    boolean(
        "sidebar.native_scrollbars",
        true,
        "Use a plain scrollbar instead of the sidebar's overlay scrollbar.",
    ),
    boolean(
        "sidebar.native_scrollbars_thin",
        true,
        "Use a thin plain scrollbar.",
    ),
    boolean(
        "sidebar.native_scrollbars_left",
        false,
        "Place the plain scrollbar on the left.",
    ),
    text(
        "sidebar.copy_tree_indent",
        "",
        "Text repeated for each selected ancestor when copying tabs.",
    ),
    text(
        "sidebar.copy_multi_bullet",
        "",
        "Text substituted for %B when copying multiple tabs.",
    ),
    text(
        "sidebar.copy_templates",
        "HTML:%B<a href=\"%U\">%CT</a>\nMarkdown:%B[%CT](%U)",
        "One Name:template per line. Tokens: %B bullet, %U URL, %T title, %CT custom title or title.",
    ),
    integer(
        "sidebar.tooltip_delay",
        100,
        0,
        5000,
        "Delay in milliseconds before updating tab tooltip details.",
    ),
    text(
        "sidebar.font_family",
        "",
        "Sidebar font family. Empty uses the browser UI font.",
    ),
    choice(
        "sidebar.font_size",
        "m",
        &["xxs", "xs", "s", "m", "l", "xl", "xxl"],
        "Sidebar font size, independent of the page and browser toolbar.",
    ),
    choice(
        "tabs.close_button",
        "hover",
        &["always", "hover", "none"],
        "When to show the close button on tabs with a title.",
    ),
    integer(
        "tabs.title_lines_max",
        1,
        1,
        12,
        "Maximum lines for tab titles; pinned icons do not expand.",
    ),
    choice(
        "tabs.title_lines_break",
        "w",
        &["w", "c"],
        "Wrap multi-line titles at words (w) or characters (c).",
    ),
    text(
        "sidebar.style_variables",
        "",
        "Native sidebar color variables. Edit and preview in Sidebar styles.",
    ),
    text(
        "sidebar.group_style_variables",
        "",
        "Native group page color variables. Edit and preview in Sidebar styles.",
    ),
    boolean(
        "sidebar.animations",
        true,
        "Animate sidebar indicators and popups.",
    ),
    choice(
        "sidebar.animation_speed",
        "norm",
        &["fast", "norm", "slow"],
        "Sidebar animation speed.",
    ),
    choice(
        "sidebar.theme",
        "proton",
        &["proton", "plain"],
        "Sidebar surface style.",
    ),
    choice(
        "sidebar.density",
        "default",
        &["compact", "default", "loose"],
        "Sidebar tab and control spacing.",
    ),
    choice(
        "sidebar.color_scheme",
        "ff",
        &["dark", "light", "sys", "ff"],
        "Sidebar palette: dark, light, system, or browser theme.",
    ),
    choice(
        "tabs.url_in_tooltip",
        "full",
        &["full", "stripped", "none"],
        "URL detail in tab tooltips.",
    ),
    boolean(
        "tabs.container_in_tooltip",
        true,
        "Include the container name in tab tooltips.",
    ),
    boolean(
        "tabs.force_update_tooltip",
        false,
        "Update tab tooltip details without waiting for the tooltip delay.",
    ),
    boolean(
        "tabs.preview",
        false,
        "Show a WebKit image preview on tab hover.",
    ),
    choice(
        "tabs.preview_mode",
        "p",
        &["p", "i"],
        "Tab preview mode: popup (p) or inline (i).",
    ),
    choice(
        "tabs.preview_popup_fallback",
        "i",
        &["i", "n"],
        "When the popup cannot fit, use inline (i) or no preview (n).",
    ),
    integer(
        "tabs.preview_inline_height",
        0,
        0,
        600,
        "Inline preview height in logical px; 0 uses the image aspect ratio.",
    ),
    integer(
        "tabs.preview_popup_width",
        280,
        100,
        800,
        "Popup preview width in logical px.",
    ),
    integer(
        "tabs.preview_title",
        2,
        0,
        4,
        "Maximum title lines in the popup preview; 0 hides the title.",
    ),
    integer(
        "tabs.preview_url",
        1,
        0,
        4,
        "Maximum URL lines in the popup preview; 0 hides the URL.",
    ),
    choice(
        "tabs.preview_side",
        "right",
        &["left", "right"],
        "Side of the page to anchor the popup preview to.",
    ),
    integer(
        "tabs.preview_delay",
        450,
        0,
        5000,
        "Tab preview hover delay in milliseconds.",
    ),
    boolean(
        "tabs.preview_follow_mouse",
        true,
        "Move the preview vertically with the pointer within the hovered tab.",
    ),
    integer(
        "tabs.preview_offset_y",
        0,
        -500,
        500,
        "Vertical popup preview offset in logical px.",
    ),
    integer(
        "tabs.preview_offset_x",
        0,
        -500,
        500,
        "Horizontal popup preview offset in logical px.",
    ),
    integer(
        "tabs.preview_crop_right",
        0,
        0,
        100,
        "Logical pixels to crop from the right of the popup image.",
    ),
    boolean(
        "tabs.unread_mark",
        false,
        "Mark tabs opened in the background until they are selected.",
    ),
    boolean(
        "tabs.badge",
        true,
        "Show tab badges matched by the badge rules.",
    ),
    text(
        "tabs.badge_rules",
        "minIdleTime:5000; urgent",
        "One badge rule per line. Separate options with semicolon and space. Shift+Enter inserts a line.",
    ),
    boolean("tabs.colorize", false, "Tint tabs by their source."),
    choice(
        "tabs.colorize_source",
        "domain",
        &["domain", "container"],
        "Color source for individual tabs.",
    ),
    boolean(
        "tabs.colorize_branches",
        false,
        "Tint each tab branch by its root's URL or domain.",
    ),
    choice(
        "tabs.colorize_branches_source",
        "url",
        &["url", "domain"],
        "Color source for branches.",
    ),
    boolean(
        "tabs.inherit_custom_color",
        true,
        "Use the closest ancestor tab's custom color when the tab has none.",
    ),
    boolean(
        "tabs.close_undo_notification",
        true,
        "Show an Undo notification when closing multiple tabs together.",
    ),
];
