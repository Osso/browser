//! Sidebery density, palette, animation and scrollbar settings for the sidebar.

use std::time::Duration;

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode, ScrollbarPlacement};
use gpui_kit::{Div, InteractiveElement, Pixels, Rgba, SharedString, Stateful, Styled};
use gpui_kit::{WindowAppearance, px, rgb, rgba};
use unicode_segmentation::UnicodeSegmentation as _;

#[path = "style_variables.rs"]
pub(super) mod variables;

use super::style;
use crate::containers::ContainerColor;
use crate::prefs::Prefs;

const LIGHT_FRAME_BG: u32 = 0xeaeaea;
const LIGHT_FRAME_FG: u32 = 0x222222;
const LIGHT_TOOLBAR_BG: u32 = 0xfafafa;
const LIGHT_TOOLBAR_FG: u32 = 0x111111;
const LIGHT_ACTIVE_BG: u32 = 0xffffff;
const LIGHT_ACTIVE_FG: u32 = 0x000000;
const LIGHT_HOVER: u32 = 0x00000012;
const LIGHT_INDENT: u32 = 0xcccccc;
const DARK_SCROLLBAR: u32 = 0xffffff46;
const LIGHT_SCROLLBAR: u32 = 0x00000046;

pub(super) struct SidebarAppearance {
    pub font: Option<SharedString>,
    pub dark: bool,
    pub plain: bool,
    pub margin: f32,
    pub radius: f32,
    pub height_delta: f32,
    pub animation: Option<Duration>,
    typography: Typography,
    variables: variables::StyleVariables,
    scrollbar: ScrollbarAppearance,
}

impl SidebarAppearance {
    pub fn read(prefs: &Prefs, system: WindowAppearance) -> Self {
        let plain = prefs.str("sidebar.theme") == "plain";
        let (margin, radius, height_delta) = density(prefs.str("sidebar.density"), plain);
        let font = prefs.str("sidebar.font_family").trim();
        Self {
            font: (!font.is_empty()).then(|| SharedString::from(font.to_owned())),
            dark: is_dark(prefs.str("sidebar.color_scheme"), system),
            plain,
            margin,
            radius,
            height_delta,
            animation: animation_duration(prefs),
            typography: Typography::read(prefs),
            variables: variables::StyleVariables::read(prefs.str("sidebar.style_variables")),
            scrollbar: ScrollbarAppearance::read(prefs),
        }
    }

    pub fn with_color_variables(mut self, variables: variables::StyleVariables) -> Self {
        self.variables = variables;
        self
    }

    pub fn row_height(&self) -> f32 {
        self.first_line_height() + (self.typography.lines - 1) as f32 * style::TITLE_LINE
    }

    pub fn row_gap(&self) -> f32 {
        // GPUI rounds the title padding, line and row gap separately. Keep
        // default-density hit targets intact and put the correction in the gap.
        const DEFAULT_ROW_GAP: f32 = 1.375;
        if self.margin == style::MARGIN {
            DEFAULT_ROW_GAP
        } else {
            self.margin
        }
    }

    pub fn row_pitch(&self) -> f32 {
        self.row_height() + self.row_gap()
    }

    pub fn first_line_height(&self) -> f32 {
        style::TAB_HEIGHT + self.height_delta
    }

    pub fn tab_font(&self) -> Pixels {
        style::sidebar_tab_font(self.typography.root)
    }

    pub fn title_style(&self, title: Div) -> Div {
        let title = title.line_height(style::scaled_px(style::TITLE_LINE));
        if self.typography.lines == 1 {
            return title.truncate();
        }
        title.overflow_hidden().line_clamp(self.typography.lines)
    }

    pub fn title_text(&self, title: SharedString) -> SharedString {
        if self.typography.lines == 1 || !self.typography.break_characters {
            return title;
        }
        insert_character_wrap_points(&title).into()
    }

    pub fn close_button(&self, button: Stateful<Div>) -> Stateful<Div> {
        match self.typography.close {
            CloseButton::Always => button,
            CloseButton::Hover => button.invisible().group_hover("tab-row", |s| s.visible()),
            CloseButton::None => button.hidden(),
        }
    }

    pub fn reserve_close_title_padding(&self, title: Div) -> Div {
        let space = style::scaled_px(self.first_line_height());
        match self.typography.close {
            CloseButton::Always => title.pr(space),
            CloseButton::Hover => title.group_hover("tab-row", |s| s.pr(space)),
            CloseButton::None => title,
        }
    }

    pub fn frame_bg(&self) -> Rgba {
        self.variables
            .frame_bg
            .unwrap_or_else(|| self.palette(style::frame_bg(), LIGHT_FRAME_BG))
    }

    pub fn frame_fg(&self) -> Rgba {
        self.variables
            .frame_fg
            .unwrap_or_else(|| self.palette(style::frame_fg(), LIGHT_FRAME_FG))
    }

    pub fn toolbar_bg(&self) -> Rgba {
        self.variables
            .toolbar_bg
            .unwrap_or_else(|| self.palette(style::toolbar_bg(), LIGHT_TOOLBAR_BG))
    }

    pub fn toolbar_fg(&self) -> Rgba {
        self.variables
            .toolbar_fg
            .unwrap_or_else(|| self.palette(style::toolbar_fg(), LIGHT_TOOLBAR_FG))
    }

    pub fn marker_color(&self, color: ContainerColor) -> Rgba {
        match color {
            ContainerColor::Toolbar => self.toolbar_fg(),
            _ => style::container_color(color),
        }
    }

    pub fn active_bg(&self) -> Rgba {
        self.variables
            .active_bg
            .unwrap_or_else(|| self.palette(style::active_bg(), LIGHT_ACTIVE_BG))
    }

    pub fn tab_fg(&self, active: bool) -> Rgba {
        if active {
            self.variables
                .active_fg
                .unwrap_or_else(|| self.palette(style::active_fg(), LIGHT_ACTIVE_FG))
        } else {
            self.frame_fg()
        }
    }

    pub fn hover_overlay(&self) -> Rgba {
        if self.dark {
            style::hover_overlay()
        } else {
            rgba(LIGHT_HOVER)
        }
    }

    pub fn indent_line(&self) -> Rgba {
        self.palette(style::indent_line(), LIGHT_INDENT)
    }

    fn palette(&self, dark: Rgba, light: u32) -> Rgba {
        if self.dark { dark } else { rgb(light) }
    }

    pub fn scrollbar(&self, handle: &(impl ScrollbarHandle + Clone)) -> Option<Scrollbar> {
        self.scrollbar
            .show
            .then(|| self.scrollbar.render(handle, self).viewport_from_layout())
    }
}

const ZERO_WIDTH_BREAK: char = '\u{200b}';

fn insert_character_wrap_points(title: &str) -> String {
    let mut text = String::with_capacity(title.len());
    for (index, grapheme) in title.graphemes(true).enumerate() {
        if index > 0 {
            text.push(ZERO_WIDTH_BREAK);
        }
        text.push_str(grapheme);
    }
    text
}

struct Typography {
    root: f32,
    lines: usize,
    break_characters: bool,
    close: CloseButton,
}

enum CloseButton {
    Always,
    Hover,
    None,
}

impl Typography {
    fn read(prefs: &Prefs) -> Self {
        Self {
            root: style::sidebar_root_font(prefs.str("sidebar.font_size")),
            lines: prefs.int("tabs.title_lines_max") as usize,
            break_characters: prefs.str("tabs.title_lines_break") == "c",
            close: match prefs.str("tabs.close_button") {
                "always" => CloseButton::Always,
                "none" => CloseButton::None,
                _ => CloseButton::Hover,
            },
        }
    }
}

fn density(setting: &str, plain: bool) -> (f32, f32, f32) {
    match (setting, plain) {
        ("compact", _) => (1., 2., -2.),
        ("loose", true) => (3., 5., 2.),
        ("loose", false) => (3., 7., 2.),
        (_, true) => (style::MARGIN, 3., 0.),
        _ => (style::MARGIN, style::RADIUS, 0.),
    }
}

fn is_dark(setting: &str, system: WindowAppearance) -> bool {
    match setting {
        "light" => false,
        "sys" => matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
        // Firefox theme mode uses the browser's own chrome palette, which is dark.
        _ => true,
    }
}

fn animation_duration(prefs: &Prefs) -> Option<Duration> {
    let millis = match prefs.str("sidebar.animation_speed") {
        "fast" => 120,
        "slow" => 200,
        _ => 160,
    };
    prefs
        .bool("sidebar.animations")
        .then(|| Duration::from_millis(millis))
}

struct ScrollbarAppearance {
    show: bool,
    plain: bool,
    thin: bool,
    left: bool,
}

impl ScrollbarAppearance {
    fn read(prefs: &Prefs) -> Self {
        Self {
            show: prefs.bool("sidebar.show_scrollbar"),
            plain: prefs.bool("sidebar.native_scrollbars"),
            thin: prefs.bool("sidebar.native_scrollbars_thin"),
            left: prefs.bool("sidebar.native_scrollbars_left"),
        }
    }

    fn render(
        &self,
        handle: &(impl ScrollbarHandle + Clone),
        appearance: &SidebarAppearance,
    ) -> Scrollbar {
        if !self.plain {
            return Scrollbar::vertical(handle).mode(ScrollbarMode::Scrolling);
        }
        let width = style::scaled_px(if self.thin { 6. } else { 12. });
        let placement = if self.left {
            ScrollbarPlacement::BottomLeft
        } else {
            ScrollbarPlacement::BottomRight
        };
        let tint = if appearance.dark {
            rgba(DARK_SCROLLBAR)
        } else {
            rgba(LIGHT_SCROLLBAR)
        };
        Scrollbar::vertical(handle)
            .placement(placement)
            .mode(ScrollbarMode::Always)
            .styles(|styles| {
                styles
                    .track(|track| track.width(width))
                    .thumb(|thumb| thumb.bg(tint).width(width).inset(px(0.)).radius(px(0.)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_defaults_keep_one_line_and_use_sideberys_medium_font() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let original = SidebarAppearance::read(&prefs, WindowAppearance::Dark);
        assert_eq!(original.row_height(), style::TAB_HEIGHT);
        assert_eq!(original.tab_font(), style::scaled_px(15.));
        prefs
            .set("tabs.title_lines_max", crate::prefs::PrefValue::Int(3))
            .unwrap();
        prefs
            .set(
                "sidebar.font_size",
                crate::prefs::PrefValue::Str("xxl".into()),
            )
            .unwrap();
        let changed = SidebarAppearance::read(&prefs, WindowAppearance::Dark);
        assert_eq!(
            changed.row_height(),
            style::TAB_HEIGHT + 2. * style::TITLE_LINE
        );
        assert!(changed.tab_font() > original.tab_font());
        assert_eq!(changed.first_line_height(), original.first_line_height());
    }

    #[test]
    fn character_wrap_preserves_combining_marks_and_joined_emoji() {
        const COMBINED: &str = "e\u{0301}";
        const FAMILY: &str = "👨‍👩‍👧‍👦";
        let title = format!("X{COMBINED}{FAMILY}猫");
        let wrapped = insert_character_wrap_points(&title);
        let points: Vec<_> = wrapped.split(ZERO_WIDTH_BREAK).collect();
        assert_eq!(points, ["X", COMBINED, FAMILY, "猫"]);
        assert_eq!(points.concat(), title);
    }

    #[test]
    fn browser_palette_remains_dark_but_system_mode_tracks_system() {
        assert!(is_dark("ff", WindowAppearance::Light));
        assert!(!is_dark("sys", WindowAppearance::Light));
        assert!(is_dark("sys", WindowAppearance::Dark));
        assert!(!is_dark("light", WindowAppearance::Dark));
    }
}
