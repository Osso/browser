//! Sidebar geometry and palette from Sidebery 5: Proton, dark colors, and
//! default density. Live sidebar typography is selected in `appearance.rs`.
//! Source files are under `src/styles/` in the Sidebery repository
//! (`vars.styl`, `sidebar/tab.styl`, `sidebar/bar.navigation.styl`,
//! `sidebar/bar.pinned-tabs.styl`, `sidebar/panel.tabs.styl`). Colours are
//! Sidebery's dark fallbacks, used when the Firefox theme gives none.

mod noctalia;
mod scheme;
mod site_icon;
mod visible_icon;

pub(crate) use noctalia::{apply_highlight, follow_accent};
use scheme::current;
pub use scheme::{Colors, colors, in_scheme, is_dark, is_system_dark};
pub(crate) use scheme::{apply_color_scheme, follow_system, read_system_scheme};
pub use site_icon::{SiteIcon, site_icon};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

use gpui_kit::component::Theme;
use gpui_kit::{App, Hsla, Pixels, Rgba, px, rgb, rgba};

use crate::colors::ContainerColor;
use crate::prefs::Prefs;
use crate::prefs::appearance::INTERFACE_SIZE;

const DEFAULT_TEXT_SCALE: f64 = 1.0;
static DESKTOP_TEXT_SCALE: OnceLock<f64> = OnceLock::new();
/// The user's size for Browser's own controls, in percent.
static INTERFACE_PERCENT: AtomicU16 = AtomicU16::new(100);

pub fn initialize_text_scale(factor: f64) {
    DESKTOP_TEXT_SCALE
        .set(factor)
        .expect("desktop text scale is set once at startup");
}

/// The desktop's text scale alone, which page zoom also follows.
pub fn text_scale() -> f64 {
    DESKTOP_TEXT_SCALE
        .get()
        .copied()
        .unwrap_or(DEFAULT_TEXT_SCALE)
}

/// Chrome lengths are logical pixels; the compositor applies output scale.
pub fn scaled_px(base: f32) -> Pixels {
    let interface = f32::from(INTERFACE_PERCENT.load(Ordering::Relaxed)) / 100.;
    px(base * text_scale() as f32 * interface)
}

/// Resizes Browser's own controls in every window. Pages keep their zoom.
pub(crate) fn apply_interface_size(prefs: &Prefs, cx: &mut App) {
    let percent = u16::try_from(prefs.int(INTERFACE_SIZE)).expect("the preference is 70 to 130");
    INTERFACE_PERCENT.store(percent, Ordering::Relaxed);
    Theme::global_mut(cx).font_size = rem_size();
    cx.refresh_windows();
}

/// GPUI uses a 16 px base rem for built-in control sizes and fonts.
pub fn rem_size() -> Pixels {
    scaled_px(16.0)
}

/// Root font size for font size "s" (`services/styles.fg.ts`).
const ROOT_FONT: f32 = 15.5;

/// Sidebery's `rem(n)`: n/16 of the root font size.
fn rem(n: f32) -> Pixels {
    scaled_px(n / 16.0 * ROOT_FONT)
}

pub fn tab_font() -> Pixels {
    rem(15.0)
}

pub(super) fn sidebar_root_font(size: &str) -> f32 {
    match size {
        "xxs" => 14.5,
        "xs" => 15.,
        "s" => 15.5,
        "l" => 16.5,
        "xl" => 17.,
        "xxl" => 17.5,
        _ => 16.,
    }
}

pub(super) fn sidebar_tab_font(root: f32) -> Pixels {
    sidebar_text_size(root, 15.)
}

pub(super) fn sidebar_text_size(root: f32, medium_size: f32) -> Pixels {
    scaled_px(medium_size / 16. * root)
}

/// Folded-branch child counts.
pub fn count_font() -> Pixels {
    rem(9.0)
}

// The live Firefox sidebar spans 297 physical pixels, excluding the window border.
pub const SIDEBAR_WIDTH: f32 = 203.0;
pub const SIDEBAR_TOP: f32 = 2.0;
pub const SIDEBAR_SEARCH_HEIGHT: f32 = 34.0;

// vars.styl, density "default".
pub const MARGIN: f32 = 2.0;
pub const RADIUS: f32 = 5.0;

// tab.styl
pub const TAB_PADDING: f32 = 2.25;
pub const TITLE_LINE: f32 = 20.0;
pub const TITLE_PADDING: f32 = 3.0;
/// Row height: padding, title line and title padding (`--tabs-min-height`).
pub const TAB_HEIGHT: f32 = TAB_PADDING * 2.0 + TITLE_LINE + TITLE_PADDING * 2.0;
pub const INDENT: f32 = 10.0;
pub const FAVICON: f32 = 16.0;
/// Space around the favicon (`--tabs-fav-margin`).
pub const FAV_MARGIN: f32 = (TITLE_LINE - FAVICON + TITLE_PADDING * 2.0) / 2.0;
pub const CLOSE_MARGIN: f32 = 2.0;
pub const AUDIO_BUTTON: f32 = 22.0;
pub const UNLOADED_FAVICON_OPACITY: f32 = 0.48;
pub const UNLOADED_TITLE_OPACITY: f32 = 0.56;
pub const PINNED_SIZE: f32 = 30.0;
pub const PINNED_FAVICON: f32 = FAVICON;
pub const PINNED_STRIPE: f32 = FAVICON;
// One extra logical pixel counters GPUI's per-cell rounding at 13/12.
pub const GRID_GAP: f32 = 3.0;
pub const GRID_INSET: f32 = MARGIN;

// bar.navigation.styl
pub const NAV_BUTTON: f32 = 30.0;
pub const NAV_HEIGHT: f32 = NAV_BUTTON + MARGIN * 2.0;
#[cfg(any(feature = "bookmarks", feature = "panels"))]
pub const NAV_ICON: f32 = 16.0;
#[cfg(feature = "panels")]
pub const NAV_COUNT_FONT: f32 = 10.0;
#[cfg(feature = "panels")]
pub const NAV_COUNT_LINE: f32 = 11.0;
#[cfg(feature = "panels")]
pub const NAV_CONTROL_SPACER: f32 = 4.0;
#[cfg(feature = "panels")]
pub const NAV_PICKER_MAX_HEIGHT: f32 = 260.;
#[cfg(feature = "panels")]
pub const NAV_MIN_INLINE_BUTTON: f32 = 25.;
#[cfg(feature = "panels")]
pub const PANEL_CHOICE: f32 = 22.;

// panel.tabs.styl
pub const NEW_TAB_BUTTON: f32 = 30.0;
pub const WINDOW_PICKER_WIDTH: f32 = 360.0;
pub const WINDOW_PREVIEW_HEIGHT: f32 = 104.0;
pub const AUDIO_ICON_SIZE: f32 = 12.0;
pub const UNREAD_OFFSET_X: f32 = 3.0;
pub const UNREAD_OFFSET_Y: f32 = 2.0;
pub const UNREAD_SIZE: f32 = 5.0;
pub const PREVIEW_EDGE: f32 = 6.0;

/// Pixels the pointer moves left per tree level when dropping
/// (`drag-and-drop.fg.ts`: `(clientX - startX) / 12`).
pub const DROP_LEVEL_STEP: f32 = 12.0;

/// Width of the left-side drag marker region.
pub const DRAG_POINTER_WIDTH: f32 = 32.0;

/// Gives shared widgets Browser's own surfaces instead of the theme's own.
pub fn use_surface_colors(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    theme.colors.background = frame_bg().into();
    theme.colors.group_box = frame_bg().into();
}

pub fn frame_bg() -> Rgba {
    current(|colors| colors.frame_bg)
}

pub fn frame_fg() -> Rgba {
    current(|colors| colors.frame_fg)
}

pub fn toolbar_bg() -> Rgba {
    current(|colors| colors.toolbar_bg)
}

pub fn toolbar_fg() -> Rgba {
    current(|colors| colors.toolbar_fg)
}

#[cfg(feature = "panels")]
pub fn nav_active_bg() -> Rgba {
    current(|colors| colors.nav_active_bg)
}

/// Overlay on hovered rows and buttons.
pub fn hover_overlay() -> Rgba {
    current(|colors| colors.hover_overlay)
}

/// Overlay on pressed rows and buttons.
pub fn pressed_overlay() -> Rgba {
    current(|colors| colors.pressed_overlay)
}

/// Active tab background (`--active-el-bg`).
pub fn active_bg() -> Rgba {
    current(|colors| colors.active_bg)
}

pub fn active_fg() -> Rgba {
    current(|colors| colors.active_fg)
}

pub fn accent() -> Rgba {
    sidebar_accent(is_dark())
}

/// What the System highlight shows, whichever highlight is in use.
pub fn system_accent() -> Rgba {
    noctalia::system_primary().unwrap_or_else(|| current(|colors| colors.accent))
}

pub fn blue_accent() -> Rgba {
    rgb(0x366ffb)
}

pub fn sidebar_accent(dark: bool) -> Rgba {
    noctalia::primary().unwrap_or_else(|| rgba(colors(dark).accent))
}

/// The accent as text, an icon or a thin line. It is darker or lighter where it would be hard to
/// see, as the accent of a light desktop can be on the dark sidebar.
pub fn accent_mark(dark: bool) -> Rgba {
    let accent = sidebar_accent(dark);
    gpui_widgets::readable(accent.into(), rgba(colors(dark).frame_bg).into()).into()
}

pub fn on_accent() -> Rgba {
    noctalia::foreground().unwrap_or_else(address_bg)
}

/// Tree level lines.
pub fn indent_line() -> Rgba {
    current(|colors| colors.indent_line)
}

/// The spinner's track (`--tabs-progress-bg`).
pub fn progress_track() -> Rgba {
    current(|colors| colors.progress_track)
}

pub fn with_opacity(color: Rgba, opacity: f32) -> Hsla {
    let mut color: Hsla = color.into();
    color.a *= opacity;
    color
}

/// The color of a panel or a container. Sidebery darkens yellow and purple on a light toolbar.
pub fn marker_color(color: ContainerColor, dark: bool) -> Rgba {
    const LIGHT_YELLOW: u32 = 0xf7c500;
    const LIGHT_PURPLE: u32 = 0xaf51f5;
    match (color, dark) {
        (ContainerColor::Toolbar, _) => rgba(colors(dark).toolbar_fg),
        (ContainerColor::Yellow, false) => rgb(LIGHT_YELLOW),
        (ContainerColor::Purple, false) => rgb(LIGHT_PURPLE),
        _ => container_color(color),
    }
}

pub fn container_color(color: ContainerColor) -> Rgba {
    // Sidebery's palette for a dark toolbar.
    const BLUE: u32 = 0x37adff;
    const TURQUOISE: u32 = 0x00c79a;
    const GREEN: u32 = 0x51cd00;
    const YELLOW: u32 = 0xffcb00;
    const ORANGE: u32 = 0xff9f00;
    const RED: u32 = 0xff613d;
    const PINK: u32 = 0xff4bda;
    const PURPLE: u32 = 0xc071fc;
    match color {
        ContainerColor::Blue => rgb(BLUE),
        ContainerColor::Turquoise => rgb(TURQUOISE),
        ContainerColor::Green => rgb(GREEN),
        ContainerColor::Yellow => rgb(YELLOW),
        ContainerColor::Orange => rgb(ORANGE),
        ContainerColor::Red => rgb(RED),
        ContainerColor::Pink => rgb(PINK),
        ContainerColor::Purple => rgb(PURPLE),
        ContainerColor::Toolbar => toolbar_fg(),
    }
}

/// Sidebery's icons (MIT, see `assets/icons/LICENSE-sidebery`), drawn with
/// the element's text colour.
pub mod icon {
    pub const SEARCH: &[u8] = include_bytes!("../../assets/icons/search.svg");
    pub const EXPAND: &[u8] = include_bytes!("../../assets/icons/expand.svg");
    pub const LOUD: &[u8] = include_bytes!("../../assets/icons/loud-badge.svg");
    pub const MUTE: &[u8] = include_bytes!("../../assets/icons/mute-badge.svg");
    pub const AUDIO_PAUSED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M5 2h2v12H5zm4 0h2v12H9z"/></svg>"#;
    pub const CLOSE: &[u8] = include_bytes!("../../assets/icons/close.svg");
    pub const PLUS: &[u8] = include_bytes!("../../assets/icons/plus.svg");
    #[cfg(any(feature = "bookmarks", feature = "panels"))]
    pub const SETTINGS: &[u8] = include_bytes!("../../assets/icons/settings.svg");
    /// Shown for pages without a favicon.
    pub const WEB: &[u8] = include_bytes!("../../assets/icons/web.svg");
    pub const SPINNER_TRACK: &[u8] = include_bytes!("../../assets/icons/spinner-track.svg");
    pub const SPINNER_ARC: &[u8] = include_bytes!("../../assets/icons/spinner-arc.svg");
    pub const RELOAD: &[u8] = include_bytes!("../../assets/icons/reload.svg");
    pub const CLOCK: &[u8] = include_bytes!("../../assets/icons/clock.svg");
    #[cfg(any(feature = "bookmarks", feature = "panels", feature = "history"))]
    pub const TRASH: &[u8] = include_bytes!("../../assets/icons/trash.svg");
    pub const TOOLBAR_BACK: &[u8] = include_bytes!("../../assets/icons/toolbar-back.svg");
    #[cfg(any(feature = "bookmarks", feature = "panels"))]
    pub const UNLOAD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2v8m-3-3 3 3 3-3M2.5 10v3.5h11V10"/></svg>"#;
}

pub mod menu {
    use gpui_kit::{Pixels, Rgba};

    pub const WIDTH: f32 = 192.;
    pub const ROW: f32 = 26.;
    pub const TOOLS: f32 = 30.;
    pub const OUTER: f32 = 2.;
    pub const INNER: f32 = 4.;
    pub const POPUP_RADIUS: f32 = 6.;
    pub const ROW_RADIUS: f32 = 4.;
    pub const DISABLED: f32 = 0.4;
    pub const ICON: f32 = 16.;
    pub const SEPARATOR: f32 = 1. + OUTER * 2.;
    pub const TAB_COLORS: &[(&str, Option<u32>)] = &[
        ("Default", None),
        ("Blue", Some(0x37adff)),
        ("Turquoise", Some(0x00c79a)),
        ("Green", Some(0x51cd00)),
        ("Yellow", Some(0xffcb00)),
        ("Orange", Some(0xff9f00)),
        ("Red", Some(0xff613d)),
        ("Pink", Some(0xff4bda)),
        ("Purple", Some(0xaf51f5)),
    ];

    pub fn font() -> Pixels {
        super::rem(14.)
    }

    pub fn hover() -> Rgba {
        super::current(|colors| colors.menu_hover)
    }
}

// Firefox's live toolbar has adjacent targets with smaller hover plates.
// At text factor 1.35 and output scale 13/12, 40.0 rounds up to 59 physical pixels.
pub const TOOLBAR_HEIGHT: f32 = 39.9;
pub const TOOLBAR_PADDING: f32 = 8.0;
pub const TOOLBAR_NAV_SLOT: f32 = 36.0;
pub const TOOLBAR_NAV_PLATE: f32 = 32.0;
pub const TOOLBAR_NAV_ICON: f32 = 16.0;
pub const TOOLBAR_ADDRESS_GAP: f32 = 6.0;
pub const ADDRESS_HEIGHT: f32 = 32.0;
pub const ADDRESS_ICON: f32 = 20.0;
pub const ADDRESS_ICON_GAP: f32 = 8.0;
pub const SUGGESTION_OFFSET: f32 = 3.0;
pub const SUGGESTION_PADDING: f32 = 4.0;
pub const SUGGESTION_ICON: f32 = 18.0;
pub const SUGGESTION_ROW_PADDING: f32 = 8.0;
pub const SUGGESTION_ICON_GAP: f32 = 8.0;

// Balance Firefox's asymmetric insets with the page frame's uniform gap.
pub const PAGE_GAP: f32 = 1.0;
pub const PAGE_BORDER: f32 = 1.0;

pub fn page_border_color() -> Rgba {
    current(|colors| colors.page_border)
}

pub fn address_bg() -> Rgba {
    current(|colors| colors.address_bg)
}

/// The path and query after the highlighted host.
pub fn dim_fg() -> Rgba {
    current(|colors| colors.dim_fg)
}

// Page toolbar tokens must not change the Sidebery navigation bar.
pub const ADDRESS_RADIUS: f32 = ADDRESS_HEIGHT / 2.0;
pub const ADDRESS_PADDING: f32 = 10.0;
pub const ADDRESS_FONT: f32 = 15.4;
pub const SUGGESTION_HEIGHT: f32 = 32.0;
/// A row with the page title above its address.
pub const SUGGESTION_PAGE_HEIGHT: f32 = 36.0;

pub fn page_toolbar_bg() -> Rgba {
    current(|colors| colors.page_toolbar_bg)
}

pub fn address_detail_fg() -> Rgba {
    current(|colors| colors.address_detail_fg)
}

pub fn security_icon_fg() -> Rgba {
    current(|colors| colors.security_icon_fg)
}

/// The text of an error.
pub fn danger_fg() -> Rgba {
    current(|colors| colors.danger_fg)
}

/// A clear button that waits for its second click.
#[cfg(feature = "history")]
pub fn clear_confirm_fg() -> Rgba {
    current(|colors| colors.clear_confirm_fg)
}

/// The edge of the selected suggestion.
pub fn selected_border() -> Rgba {
    current(|colors| colors.selected_border)
}

/// The edge of the audio badge on a pinned tab.
pub fn badge_border() -> Rgba {
    current(|colors| colors.badge_border)
}

pub fn nav_enabled_fg() -> Rgba {
    current(|colors| colors.nav_enabled_fg)
}

pub fn nav_disabled_fg() -> Rgba {
    current(|colors| colors.nav_disabled_fg)
}

#[cfg(test)]
mod tests {
    use super::sidebar_root_font;

    #[test]
    fn sidebar_font_sizes_match_sidebery_root_sizes() {
        let sizes = ["xxs", "xs", "s", "m", "l", "xl", "xxl", "unknown"].map(sidebar_root_font);
        assert_eq!(sizes, [14.5, 15., 15.5, 16., 16.5, 17., 17.5, 16.]);
    }
}
