use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use gpui_kit::component::{Colorize, Theme, ThemeColor};
use gpui_kit::{App, Hsla, Rgba};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
struct Accent {
    #[serde(rename = "mPrimary")]
    primary: Rgba,
    #[serde(rename = "mOnPrimary")]
    foreground: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Palette {
    Missing,
    Invalid,
    Valid(Accent),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    None,
    Restore,
    Install(Accent),
}

// Browser's custom controls render on the GPUI thread without an App argument.
thread_local! {
    static CURRENT: Cell<Option<Accent>> = const { Cell::new(None) };
    static ORIGINAL: Cell<Option<ThemeColor>> = const { Cell::new(None) };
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

fn read_accent(path: &Path) -> Palette {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Palette::Missing,
        Err(error) => {
            log::debug!("Cannot read {}: {error}", path.display());
            return Palette::Invalid;
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(accent) => Palette::Valid(accent),
        Err(error) => {
            log::debug!("Invalid palette at {}: {error}", path.display());
            Palette::Invalid
        }
    }
}

fn apply_change(palette: Palette, cx: &mut App) {
    let change = changed_accent(palette);
    if change != Change::None {
        Theme::update(cx, |theme| change.apply(&mut theme.colors));
    }
}

fn changed_accent(palette: Palette) -> Change {
    match palette {
        Palette::Missing if CURRENT.get().is_some() => Change::Restore,
        Palette::Valid(accent) if CURRENT.get() != Some(accent) => Change::Install(accent),
        Palette::Missing | Palette::Invalid | Palette::Valid(_) => Change::None,
    }
}

impl Change {
    fn apply(self, colors: &mut ThemeColor) {
        match self {
            Change::None => {}
            Change::Restore => restore(colors),
            Change::Install(accent) => accent.install(colors),
        }
    }
}

fn restore(colors: &mut ThemeColor) {
    if let Some(original) = ORIGINAL.take() {
        *colors = original;
    }
    CURRENT.set(None);
}

impl Accent {
    fn install(self, colors: &mut ThemeColor) {
        if CURRENT.get().is_none() {
            ORIGINAL.set(Some(*colors));
        }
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
        let original = *ThemeColor::dark();
        let mut colors = original;
        let poll = || changed_accent(read_accent(&path));
        assert_eq!(poll(), Change::None);
        assert_eq!(style::accent(), rgb(0x47cfff));
        assert_eq!(style::sidebar_accent(false), rgb(0x146fd9));
        assert_eq!(style::on_accent(), style::address_bg());
        std::fs::write(
            &path,
            r##"{"mPrimary":"#e6b450","mOnPrimary":"#0b0e14","other":1}"##,
        )
        .unwrap();
        poll().apply(&mut colors);
        assert_eq!(poll(), Change::None);
        assert_eq!(style::accent(), rgb(0xe6b450));
        assert_eq!(style::sidebar_accent(false), style::accent());
        assert_eq!(style::on_accent(), rgb(0x0b0e14));
        assert_eq!(colors.button_primary, Hsla::from(style::accent()));
        assert_eq!(colors.primary_foreground, Hsla::from(style::on_accent()));
        assert_eq!(colors.ring, colors.primary);

        std::fs::write(&path, r##"{"mPrimary":"#112233","mOnPrimary":"bad"}"##).unwrap();
        assert_eq!(poll(), Change::None);
        assert_eq!(style::accent(), rgb(0xe6b450));
        std::fs::write(&path, r##"{"mPrimary":"#e6b450","mOnPrimary":"#112233"}"##).unwrap();
        poll().apply(&mut colors);
        assert_eq!(style::on_accent(), rgb(0x112233));
        assert_eq!(
            colors.button_primary_foreground,
            Hsla::from(style::on_accent())
        );
        std::fs::write(&path, r##"{"mPrimary":"#abcdef","mOnPrimary":"#112233"}"##).unwrap();
        poll().apply(&mut colors);
        assert_eq!(style::accent(), rgb(0xabcdef));
        assert_eq!(colors.primary, Hsla::from(style::accent()));

        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(poll(), Change::None);
        assert_eq!(style::accent(), rgb(0xabcdef));
        assert_eq!(colors.primary, Hsla::from(style::accent()));
        std::fs::remove_dir(&path).unwrap();
        assert_eq!(poll(), Change::Restore);
        poll().apply(&mut colors);
        assert_eq!(poll(), Change::None);
        assert_eq!(colors, original);
        assert_eq!(style::accent(), rgb(0x47cfff));
        assert_eq!(style::sidebar_accent(false), rgb(0x146fd9));
        assert_eq!(style::on_accent(), style::address_bg());

        std::fs::write(&path, r##"{"mPrimary":"#abcdef","mOnPrimary":"#112233"}"##).unwrap();
        let change = poll();
        assert!(matches!(change, Change::Install(_)));
        change.apply(&mut colors);
        assert_eq!(poll(), Change::None);
        assert_eq!(style::accent(), rgb(0xabcdef));
        assert_eq!(style::on_accent(), rgb(0x112233));
        assert_eq!(colors.primary, Hsla::from(style::accent()));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(poll(), Change::Restore);
        poll().apply(&mut colors);
        assert_eq!(colors, original);
        assert_eq!(poll(), Change::None);
    }
}
