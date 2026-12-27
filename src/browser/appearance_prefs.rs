//! Preference entries for the sidebar appearance and tab adornments.

use super::{PrefEntry, boolean, choice, integer, text};

#[path = "config_backup.rs"]
mod backup;

pub(crate) const COLOR_SCHEME: &str = "appearance.color_scheme";
pub(crate) const SYSTEM: &str = "system";
pub(crate) const LIGHT: &str = "light";
pub(crate) const DARK: &str = "dark";
pub(crate) const HIGHLIGHT: &str = "appearance.highlight";
pub(crate) const HIGHLIGHT_SYSTEM: &str = "system";
pub(crate) const HIGHLIGHT_BLUE: &str = "blue";
pub(crate) const INTERFACE_SIZE: &str = "appearance.interface_size";

pub(super) const ENTRIES: &[PrefEntry] = &[
    choice(
        COLOR_SCHEME,
        SYSTEM,
        &[SYSTEM, LIGHT, DARK],
        "Browser's own controls are light or dark: follow the system, or always the same.",
    ),
    choice(
        HIGHLIGHT,
        "system",
        &[HIGHLIGHT_SYSTEM, HIGHLIGHT_BLUE],
        "Highlight color of buttons, focus and selection: follow the system palette, or always use blue.",
    ),
    integer(
        INTERFACE_SIZE,
        100,
        70,
        130,
        "Size of Browser's own controls in percent. Web pages keep their zoom.",
    ),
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
        "Animate sidebar indicators, popups, and the rows of opened and closed tabs.",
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
        "dark",
        &["dark", "light", "sys", "ff"],
        "Sidebar palette: dark, light, system, or the theme of Browser's other controls.",
    ),
    choice(
        "tabs.url_in_tooltip",
        "full",
        &["full", "stripped", "none"],
        "URL detail in tab tooltips.",
    ),
    #[cfg(feature = "containers")]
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
        &[
            "domain",
            #[cfg(feature = "containers")]
            "container",
        ],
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
