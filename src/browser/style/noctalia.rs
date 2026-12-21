use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use gpui_kit::component::{Colorize, Theme, ThemeColor};
use gpui_kit::{App, Hsla, Rgba};
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct Accent {
    #[serde(rename = "mPrimary")]
    primary: Rgba,
    #[serde(rename = "mOnPrimary")]
    foreground: Rgba,
}

// Browser's custom controls render on the GPUI thread without an App argument.
thread_local! {
    static CURRENT: Cell<Option<Accent>> = const { Cell::new(None) };
}

pub(super) fn primary() -> Option<Rgba> {
    CURRENT.get().map(|accent| accent.primary)
}

pub(super) fn foreground() -> Option<Rgba> {
    CURRENT.get().map(|accent| accent.foreground)
}

pub(crate) fn follow_accent(cx: &mut App) {
    let Some(home) = std::env::home_dir() else {
        log::warn!("Cannot locate the Noctalia palette without a home directory");
        return;
    };
    let path = home.join(".config/noctalia/colors.json");
    apply_change(read_accent(&path), cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let file = path.clone();
            let accent = cx
                .background_executor()
                .spawn(async move { read_accent(&file) })
                .await;
            cx.update(|cx| apply_change(accent, cx));
        }
    })
    .detach();
}

fn read_accent(path: &Path) -> Option<Accent> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            log::debug!("Cannot read {}: {error}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&bytes)
        .inspect_err(|error| log::debug!("Invalid palette at {}: {error}", path.display()))
        .ok()
}

fn apply_change(accent: Option<Accent>, cx: &mut App) {
    if let Some(accent) = changed_accent(accent) {
        Theme::update(cx, |theme| accent.install(&mut theme.colors));
    }
}

fn changed_accent(accent: Option<Accent>) -> Option<Accent> {
    accent.filter(|new| CURRENT.get() != Some(*new))
}

impl Accent {
    fn install(self, colors: &mut ThemeColor) {
        CURRENT.set(Some(self));
        let primary = Hsla::from(self.primary);
        let foreground = Hsla::from(self.foreground);
        colors.primary = primary;
        colors.primary_foreground = foreground;
        colors.primary_hover = primary.mix_oklab(foreground, 0.08);
        colors.primary_active = primary.mix_oklab(foreground, 0.16);
        colors.button_primary = primary;
        colors.button_primary_foreground = foreground;
        colors.button_primary_hover = colors.primary_hover;
        colors.button_primary_active = colors.primary_active;
        colors.ring = primary;
        colors.caret = primary;
        colors.selection = primary.opacity(0.3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::style;
    use gpui_kit::rgb;

    #[test]
    fn noctalia_reloads_complete_pairs_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.json");
        let mut colors = *ThemeColor::dark();
        let poll = || changed_accent(read_accent(&path));
        assert!(poll().is_none());
        assert_eq!(style::accent(), rgb(0x47cfff));
        std::fs::write(
            &path,
            r##"{"mPrimary":"#e6b450","mOnPrimary":"#0b0e14","other":1}"##,
        )
        .unwrap();
        poll().unwrap().install(&mut colors);
        assert!(poll().is_none());
        assert_eq!(style::accent(), rgb(0xe6b450));
        assert_eq!(style::sidebar_accent(false), style::accent());
        assert_eq!(style::on_accent(), rgb(0x0b0e14));
        assert_eq!(colors.button_primary, Hsla::from(style::accent()));
        assert_eq!(colors.primary_foreground, Hsla::from(style::on_accent()));
        assert_eq!(colors.ring, colors.primary);

        std::fs::write(&path, r##"{"mPrimary":"#112233","mOnPrimary":"bad"}"##).unwrap();
        assert!(poll().is_none());
        assert_eq!(style::accent(), rgb(0xe6b450));
        std::fs::write(&path, r##"{"mPrimary":"#e6b450","mOnPrimary":"#112233"}"##).unwrap();
        poll().unwrap().install(&mut colors);
        assert_eq!(style::on_accent(), rgb(0x112233));
        assert_eq!(
            colors.button_primary_foreground,
            Hsla::from(style::on_accent())
        );
        std::fs::write(&path, r##"{"mPrimary":"#abcdef","mOnPrimary":"#112233"}"##).unwrap();
        poll().unwrap().install(&mut colors);
        assert_eq!(style::accent(), rgb(0xabcdef));
        assert_eq!(colors.primary, Hsla::from(style::accent()));
        CURRENT.set(None);
    }
}
