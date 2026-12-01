//! Sidebery density, palette, animation and scrollbar settings for the sidebar.

use std::time::Duration;

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode, ScrollbarPlacement};
use gpui_kit::{Rgba, SharedString, WindowAppearance, px, rgb, rgba};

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
            scrollbar: ScrollbarAppearance::read(prefs),
        }
    }

    pub fn row_height(&self) -> f32 {
        style::TAB_HEIGHT + self.height_delta
    }

    pub fn frame_bg(&self) -> Rgba {
        self.palette(style::frame_bg(), LIGHT_FRAME_BG)
    }

    pub fn frame_fg(&self) -> Rgba {
        self.palette(style::frame_fg(), LIGHT_FRAME_FG)
    }

    pub fn toolbar_bg(&self) -> Rgba {
        self.palette(style::toolbar_bg(), LIGHT_TOOLBAR_BG)
    }

    pub fn toolbar_fg(&self) -> Rgba {
        self.palette(style::toolbar_fg(), LIGHT_TOOLBAR_FG)
    }

    pub fn marker_color(&self, color: ContainerColor) -> Rgba {
        match color {
            ContainerColor::Toolbar => self.toolbar_fg(),
            _ => style::container_color(color),
        }
    }

    pub fn active_bg(&self) -> Rgba {
        self.palette(style::active_bg(), LIGHT_ACTIVE_BG)
    }

    pub fn tab_fg(&self, active: bool) -> Rgba {
        if active {
            self.palette(style::active_fg(), LIGHT_ACTIVE_FG)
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

    pub fn scrollbar(&self, handle: &(impl ScrollbarHandle + Clone)) -> Scrollbar {
        self.scrollbar.render(handle, self)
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
    plain: bool,
    thin: bool,
    left: bool,
}

impl ScrollbarAppearance {
    fn read(prefs: &Prefs) -> Self {
        Self {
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
    fn browser_palette_remains_dark_but_system_mode_tracks_system() {
        assert!(is_dark("ff", WindowAppearance::Light));
        assert!(!is_dark("sys", WindowAppearance::Light));
        assert!(is_dark("sys", WindowAppearance::Dark));
        assert!(!is_dark("light", WindowAppearance::Dark));
    }
}
