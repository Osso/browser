//! Sidebery density, palette, animation and scrollbar settings for the sidebar.

use std::time::Duration;

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode, ScrollbarPlacement};
use gpui_kit::{Div, InteractiveElement, Pixels, Rgba, SharedString, Stateful, Styled};
use gpui_kit::{WindowAppearance, px, rgb, rgba};
use unicode_segmentation::UnicodeSegmentation as _;

#[path = "style_variables.rs"]
pub(super) mod variables;

use super::style;
use crate::colors::ContainerColor;
use crate::prefs::Prefs;

const LIGHT_FRAME_BG: u32 = 0xeaeaea;
const LIGHT_FRAME_FG: u32 = 0x222222;
const LIGHT_TOOLBAR_BG: u32 = 0xfafafa;
const LIGHT_TOOLBAR_FG: u32 = 0x111111;
const LIGHT_ACTIVE_BG: u32 = 0xffffff;
const LIGHT_ACTIVE_FG: u32 = 0x000000;
const LIGHT_HOVER: u32 = 0x00000012;
const LIGHT_INDENT: u32 = 0xcccccc;
const LIGHT_YELLOW: u32 = 0xf7c500;
const LIGHT_PURPLE: u32 = 0xaf51f5;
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

    pub fn has_close_button(&self) -> bool {
        !matches!(self.typography.close, CloseButton::None)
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
        // Sidebery darkens yellow and purple on a light toolbar.
        match (color, self.dark) {
            (ContainerColor::Toolbar, _) => self.toolbar_fg(),
            (ContainerColor::Yellow, false) => rgb(LIGHT_YELLOW),
            (ContainerColor::Purple, false) => rgb(LIGHT_PURPLE),
            _ => style::container_color(color),
        }
    }

    /// The active tab's color, if the user gave one.
    pub fn custom_active_bg(&self) -> Option<Rgba> {
        self.variables.active_bg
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

    /// Drop markers, selection and highlights (`--accent`).
    pub fn accent(&self) -> Rgba {
        style::sidebar_accent(self.dark)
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
    fn close_button_setting_reads_always_hover_and_none() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut close = |value: &str| {
            prefs
                .set(
                    "tabs.close_button",
                    crate::prefs::PrefValue::Str(value.into()),
                )
                .unwrap();
            Typography::read(&prefs).close
        };
        assert!(matches!(close("always"), CloseButton::Always));
        assert!(matches!(close("none"), CloseButton::None));
        assert!(matches!(close("hover"), CloseButton::Hover));
    }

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

    fn appearance(settings: &[(&str, crate::prefs::PrefValue)]) -> SidebarAppearance {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        for (name, value) in settings {
            prefs.set(name, value.clone()).unwrap();
        }
        SidebarAppearance::read(&prefs, WindowAppearance::Light)
    }

    fn text(value: &str) -> crate::prefs::PrefValue {
        crate::prefs::PrefValue::Str(value.into())
    }

    #[test]
    fn density_sets_margins_radius_and_height_for_each_theme() {
        assert_eq!(density("compact", true), (1., 2., -2.));
        assert_eq!(density("loose", true), (3., 5., 2.));
        assert_eq!(density("loose", false), (3., 7., 2.));
        assert_eq!(density("default", true), (style::MARGIN, 3., 0.));
        assert_eq!(
            density("default", false),
            (style::MARGIN, style::RADIUS, 0.)
        );
        // The default margin keeps its rounding-corrected gap; others use the margin.
        assert_eq!(appearance(&[]).row_gap(), 1.375);
        let compact = appearance(&[("sidebar.density", text("compact"))]);
        assert_eq!(compact.row_gap(), 1.);
        assert_eq!(compact.row_pitch(), style::TAB_HEIGHT - 2. + 1.);
        let loose = |theme| {
            let read = appearance(&[
                ("sidebar.density", text("loose")),
                ("sidebar.theme", text(theme)),
            ]);
            (read.plain, read.radius)
        };
        assert_eq!(loose("plain"), (true, 5.));
        assert_eq!(loose("proton"), (false, 7.));
    }

    #[test]
    fn animation_speed_and_switch_select_the_duration() {
        let duration = |speed: &str, on: bool| {
            appearance(&[
                ("sidebar.animation_speed", text(speed)),
                ("sidebar.animations", crate::prefs::PrefValue::Bool(on)),
            ])
            .animation
        };
        assert_eq!(duration("fast", true), Some(Duration::from_millis(120)));
        assert_eq!(duration("norm", true), Some(Duration::from_millis(160)));
        assert_eq!(duration("slow", true), Some(Duration::from_millis(200)));
        assert_eq!(duration("slow", false), None);
    }

    #[test]
    fn titles_get_wrap_points_only_for_multi_line_character_breaks() {
        let lines = |count| ("tabs.title_lines_max", crate::prefs::PrefValue::Int(count));
        let title = |settings: &[(&str, crate::prefs::PrefValue)]| {
            appearance(settings).title_text("ab".into()).to_string()
        };
        let wrapped = format!("a{ZERO_WIDTH_BREAK}b");
        assert_eq!(
            title(&[lines(2), ("tabs.title_lines_break", text("c"))]),
            wrapped
        );
        assert_eq!(
            title(&[lines(2), ("tabs.title_lines_break", text("w"))]),
            "ab"
        );
        assert_eq!(
            title(&[lines(1), ("tabs.title_lines_break", text("c"))]),
            "ab"
        );
    }

    #[test]
    fn light_palette_and_font_family_follow_preferences() {
        let light = appearance(&[
            ("sidebar.color_scheme", text("light")),
            ("sidebar.font_family", text("  Inter  ")),
        ]);
        assert!(!light.dark);
        assert_eq!(light.font.as_deref(), Some("Inter"));
        assert_eq!(light.frame_bg(), rgb(LIGHT_FRAME_BG));
        assert_eq!(light.tab_fg(true), rgb(LIGHT_ACTIVE_FG));
        assert_eq!(light.tab_fg(false), rgb(LIGHT_FRAME_FG));
        assert_eq!(light.hover_overlay(), rgba(LIGHT_HOVER));
        assert_eq!(light.accent(), rgb(0x146fd9));
        assert_eq!(
            light.marker_color(ContainerColor::Toolbar),
            rgb(LIGHT_TOOLBAR_FG)
        );
        assert_eq!(light.marker_color(ContainerColor::Yellow), rgb(0xf7c500));
        assert_eq!(light.marker_color(ContainerColor::Purple), rgb(0xaf51f5));
        assert_eq!(
            light.marker_color(ContainerColor::Blue),
            style::container_color(ContainerColor::Blue)
        );
        let blank = appearance(&[("sidebar.font_family", text("   "))]);
        assert!(blank.font.is_none());
        assert!(blank.dark);
        assert_eq!(
            blank.marker_color(ContainerColor::Purple),
            style::container_color(ContainerColor::Purple)
        );
        assert_eq!(blank.frame_bg(), style::frame_bg());
        assert_eq!(blank.accent(), style::accent());
    }
}
