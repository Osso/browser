//! The light and the dark colors of Browser's own controls, and which of them are in use.

use std::cell::Cell;
use std::process::Command;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Rgba, WindowAppearance, rgba};

use super::noctalia;
use crate::prefs::Prefs;
use crate::prefs::appearance::{COLOR_SCHEME, DARK, LIGHT};

/// Colors as `0xRRGGBBAA`.
pub struct Colors {
    pub frame_bg: u32,
    pub frame_fg: u32,
    pub toolbar_bg: u32,
    pub toolbar_fg: u32,
    pub active_bg: u32,
    pub active_fg: u32,
    #[cfg(feature = "panels")]
    pub nav_active_bg: u32,
    pub hover_overlay: u32,
    pub pressed_overlay: u32,
    pub menu_hover: u32,
    pub indent_line: u32,
    pub progress_track: u32,
    pub accent: u32,
    pub address_bg: u32,
    pub dim_fg: u32,
    pub page_toolbar_bg: u32,
    pub address_detail_fg: u32,
    pub security_icon_fg: u32,
    pub nav_enabled_fg: u32,
    pub nav_disabled_fg: u32,
    pub danger_fg: u32,
    #[cfg(feature = "history")]
    pub clear_confirm_fg: u32,
    pub page_border: u32,
    pub selected_border: u32,
    pub badge_border: u32,
}

const DARK_COLORS: Colors = Colors {
    frame_bg: 0x282828ff,
    frame_fg: 0xccccccff,
    toolbar_bg: 0x323232ff,
    toolbar_fg: 0xeeeeeeff,
    active_bg: 0xffffff24,
    active_fg: 0xffffffff,
    // Composited Sidebery active nav fill in the reference screenshot.
    #[cfg(feature = "panels")]
    nav_active_bg: 0x444444ff,
    hover_overlay: 0xffffff16,
    pressed_overlay: 0xffffff24,
    menu_hover: 0xcccccc29,
    // 85% frame background, 15% frame foreground.
    indent_line: 0x414141ff,
    progress_track: 0xffffff16,
    accent: 0x47cfffff,
    address_bg: 0x1c1c1cff,
    dim_fg: 0x8a8a8aff,
    page_toolbar_bg: 0x39383cff,
    address_detail_fg: 0xa3a3a3ff,
    security_icon_fg: 0xb8b8b8ff,
    nav_enabled_fg: 0xe6e6e6ff,
    nav_disabled_fg: 0x969696ff,
    danger_fg: 0xff613dff,
    #[cfg(feature = "history")]
    clear_confirm_fg: 0xdf6464ff,
    page_border: 0x14367bff,
    selected_border: 0xffffff12,
    badge_border: 0x7a7a7aff,
};

const LIGHT_COLORS: Colors = Colors {
    frame_bg: 0xeaeaeaff,
    frame_fg: 0x222222ff,
    toolbar_bg: 0xfafafaff,
    toolbar_fg: 0x111111ff,
    active_bg: 0xffffffff,
    active_fg: 0x000000ff,
    #[cfg(feature = "panels")]
    nav_active_bg: 0xffffffff,
    hover_overlay: 0x00000012,
    pressed_overlay: 0x0000001f,
    menu_hover: 0x00000014,
    indent_line: 0xccccccff,
    progress_track: 0x00000016,
    accent: 0x146fd9ff,
    address_bg: 0xffffffff,
    dim_fg: 0x6b6b6bff,
    page_toolbar_bg: 0xf6f6f8ff,
    address_detail_fg: 0x5b5b66ff,
    security_icon_fg: 0x5b5b66ff,
    nav_enabled_fg: 0x2b2b30ff,
    nav_disabled_fg: 0xa0a0a6ff,
    danger_fg: 0xb3261eff,
    #[cfg(feature = "history")]
    clear_confirm_fg: 0xb3261eff,
    page_border: 0xa9c1eeff,
    selected_border: 0x00000012,
    badge_border: 0xb0b0b0ff,
};

// Browser's custom controls render on the GPUI thread without an App argument.
thread_local! {
    static IS_DARK: Cell<bool> = const { Cell::new(true) };
    static IS_SYSTEM_DARK: Cell<bool> = const { Cell::new(true) };
    /// What GPUI said last. It says light until the desktop portal has answered.
    static IS_REPORTED_DARK: Cell<bool> = const { Cell::new(false) };
}

pub fn colors(is_dark: bool) -> &'static Colors {
    if is_dark { &DARK_COLORS } else { &LIGHT_COLORS }
}

/// A color of the scheme that is in use.
pub(super) fn current(color: impl Fn(&Colors) -> u32) -> Rgba {
    rgba(color(colors(is_dark())))
}

/// Browser's own controls are dark now. The sidebar can have its own scheme.
pub fn is_dark() -> bool {
    IS_DARK.get()
}

/// Draws a part of the window that has its own scheme, such as the sidebar. Only the colors that
/// `draw` itself asks for change, not those of elements that GPUI draws later.
pub fn in_scheme<T>(is_dark: bool, draw: impl FnOnce() -> T) -> T {
    let outer = IS_DARK.replace(is_dark);
    let drawn = draw();
    IS_DARK.set(outer);
    drawn
}

pub fn is_system_dark() -> bool {
    IS_SYSTEM_DARK.get()
}

/// Reads the system's scheme before the first window opens. Without this, a window on a dark
/// desktop would start with a white flash, because the desktop portal answers later.
pub(crate) fn read_system_scheme() {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let scheme = String::from_utf8_lossy(&output.stdout);
            IS_SYSTEM_DARK.set(scheme.contains("prefer-dark"));
        }
        Ok(output) => log::warn!(
            "Cannot read the system color scheme: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
        Err(error) => log::warn!("Cannot start gsettings for the system color scheme: {error}"),
    }
}

/// Follows a change of the system's scheme. GPUI also reports each new window, with the light
/// scheme it starts with, and that is not a change.
pub(crate) fn follow_system(appearance: WindowAppearance, prefs: &Prefs, cx: &mut App) {
    let is_reported_dark = is_dark_appearance(appearance);
    if IS_REPORTED_DARK.replace(is_reported_dark) == is_reported_dark {
        return;
    }
    IS_SYSTEM_DARK.set(is_reported_dark);
    if is_dark_choice(prefs.str(COLOR_SCHEME), is_system_dark()) != is_dark() {
        apply_color_scheme(prefs, cx);
    }
}

/// Gives Browser's own controls and the shared widgets the scheme of the settings.
pub(crate) fn apply_color_scheme(prefs: &Prefs, cx: &mut App) {
    let is_dark = is_dark_choice(prefs.str(COLOR_SCHEME), is_system_dark());
    IS_DARK.set(is_dark);
    let mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    // This replaces all colors of the theme, so the changes to them must follow.
    Theme::change(mode, None, cx);
    super::use_surface_colors(cx);
    noctalia::install_again(prefs, cx);
    super::apply_interface_size(prefs, cx);
}

fn is_dark_choice(choice: &str, is_system_dark: bool) -> bool {
    match choice {
        DARK => true,
        LIGHT => false,
        _ => is_system_dark,
    }
}

fn is_dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::appearance::SYSTEM;

    #[test]
    fn a_part_with_its_own_scheme_does_not_change_the_others() {
        assert!(is_dark());
        let inner = in_scheme(false, || current(|colors| colors.frame_bg));
        assert_eq!(inner, rgba(LIGHT_COLORS.frame_bg));
        assert!(is_dark());
    }

    #[test]
    fn browser_follows_the_system_unless_the_user_chose_a_scheme() {
        for is_system_dark in [true, false] {
            assert_eq!(is_dark_choice(SYSTEM, is_system_dark), is_system_dark);
            assert!(is_dark_choice(DARK, is_system_dark));
            assert!(!is_dark_choice(LIGHT, is_system_dark));
        }
    }
}
