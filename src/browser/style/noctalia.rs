use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::{Colorize, Theme, ThemeColor};
use gpui_kit::{App, Hsla, Rgba, black, rgb, white};
use gpui_widgets::contrast;
use serde::Deserialize;

use crate::prefs::Prefs;
use crate::prefs::appearance::{HIGHLIGHT, HIGHLIGHT_BLUE};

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
    /// The last valid Noctalia pair, kept while Blue overrides it.
    static NOCTALIA: Cell<Option<Accent>> = const { Cell::new(None) };
    static CURRENT: Cell<Option<Accent>> = const { Cell::new(None) };
    static ORIGINAL: Cell<Option<ThemeColor>> = const { Cell::new(None) };
}

pub(super) fn primary() -> Option<Rgba> {
    CURRENT.get().map(|accent| accent.primary)
}

/// The accent that the System highlight gives, also while Blue is in use.
pub(super) fn system_primary() -> Option<Rgba> {
    NOCTALIA.get().map(|accent| accent.primary)
}

pub(super) fn foreground() -> Option<Rgba> {
    CURRENT.get().map(|accent| accent.foreground)
}

pub(crate) fn follow_accent(prefs: Rc<RefCell<Prefs>>, cx: &mut App) {
    apply_highlight(&prefs.borrow(), cx);
    let Some(home) = std::env::home_dir() else {
        log::warn!("Cannot locate the Noctalia palette without a home directory");
        return;
    };
    let path = home.join(".config/noctalia/colors.json");
    record_palette(read_accent(&path));
    apply_highlight(&prefs.borrow(), cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let file = path.clone();
            let palette = cx
                .background_executor()
                .spawn(async move { read_accent(&file) })
                .await;
            record_palette(palette);
            cx.update(|cx| apply_highlight(&prefs.borrow(), cx));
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
        Ok(accent) => Palette::Valid(Accent::with_readable_foreground(accent)),
        Err(error) => {
            log::debug!("Invalid palette at {}: {error}", path.display());
            Palette::Invalid
        }
    }
}

fn record_palette(palette: Palette) {
    match palette {
        Palette::Missing => NOCTALIA.set(None),
        Palette::Valid(accent) => NOCTALIA.set(Some(accent)),
        Palette::Invalid => {}
    }
}

pub(crate) fn apply_highlight(prefs: &Prefs, cx: &mut App) {
    let change = changed_accent(prefs);
    if change != Change::None {
        Theme::update(cx, |theme| change.apply(&mut theme.colors));
    }
}

/// A new theme has replaced the colors, so the accent must go in once more.
pub(super) fn install_again(prefs: &Prefs, cx: &mut App) {
    ORIGINAL.set(None);
    CURRENT.set(None);
    apply_highlight(prefs, cx);
}

fn changed_accent(prefs: &Prefs) -> Change {
    let selected = match prefs.str(HIGHLIGHT) {
        HIGHLIGHT_BLUE => Some(Accent::blue()),
        _ => NOCTALIA.get(),
    };
    match selected {
        selected if selected == CURRENT.get() => Change::None,
        Some(accent) => Change::Install(accent),
        None => Change::Restore,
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
    fn blue() -> Self {
        Self {
            primary: super::blue_accent(),
            foreground: rgb(0xffffff),
        }
    }

    /// Puts black or white in place of a foreground that is hard to read on its own primary
    /// color, as Ayu Light's white on orange. The shared buttons do the same.
    fn with_readable_foreground(self) -> Self {
        const LARGE_TEXT: f32 = 3.;
        let primary = Hsla::from(self.primary);
        if contrast(self.foreground.into(), primary) >= LARGE_TEXT {
            return self;
        }
        let foreground = if contrast(black(), primary) > contrast(white(), primary) {
            black()
        } else {
            white()
        };
        Self {
            foreground: foreground.into(),
            ..self
        }
    }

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
    use crate::prefs::PrefValue;
    use gpui_kit::rgba;

    #[test]
    fn noctalia_reloads_complete_pairs_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.json");
        let original = *ThemeColor::dark();
        let mut colors = original;
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let poll = || {
            record_palette(read_accent(&path));
            changed_accent(&prefs)
        };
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

    #[test]
    fn accent_text_is_readable_in_the_light_scheme_of_ayu() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.json");
        std::fs::write(&path, r##"{"mPrimary":"#ff8f40","mOnPrimary":"#f8f9fa"}"##).unwrap();
        record_palette(read_accent(&path));
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut colors = *ThemeColor::light();
        changed_accent(&prefs).apply(&mut colors);

        let accent = Hsla::from(style::accent());
        assert_eq!(accent, rgb(0xff8f40).into());
        assert_eq!(style::on_accent(), black().into());
        let surface = Hsla::from(rgba(style::colors(false).frame_bg));
        assert!(contrast(style::accent_mark(false).into(), surface) >= 4.5);
        let sidebar = Hsla::from(rgba(style::colors(true).frame_bg));
        assert!(contrast(style::accent_mark(true).into(), sidebar) >= 4.5);
    }

    #[test]
    fn the_accent_of_a_light_desktop_is_readable_on_the_dark_sidebar() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.json");
        std::fs::write(&path, r##"{"mPrimary":"#1a4a8a","mOnPrimary":"#ffffff"}"##).unwrap();
        record_palette(read_accent(&path));
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut colors = *ThemeColor::light();
        changed_accent(&prefs).apply(&mut colors);

        let sidebar = Hsla::from(rgba(style::colors(true).frame_bg));
        assert!(contrast(style::accent().into(), sidebar) < 4.5);
        assert!(contrast(style::accent_mark(true).into(), sidebar) >= 4.5);
    }

    #[test]
    fn blue_overrides_noctalia_and_survives_restart_until_system_is_selected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.json");
        let prefs_path = directory.path().join("prefs.toml");
        let original = *ThemeColor::dark();
        let mut colors = original;
        let write = |text: &str| std::fs::write(&path, text).unwrap();
        let mut apply = |prefs: &Prefs| {
            record_palette(read_accent(&path));
            changed_accent(prefs).apply(&mut colors);
            colors
        };
        let choose = |prefs: &mut Prefs, choice: &str| {
            prefs.set(HIGHLIGHT, PrefValue::Str(choice.into())).unwrap();
        };

        write(r##"{"mPrimary":"#e6b450","mOnPrimary":"#0b0e14"}"##);
        let mut prefs = Prefs::load(&prefs_path).unwrap();
        assert_eq!(prefs.str(HIGHLIGHT), "system");
        apply(&prefs);
        assert_eq!(style::accent(), rgb(0xe6b450));

        choose(&mut prefs, "blue");
        let blue = apply(&prefs);
        assert_eq!(style::accent(), rgb(0x366ffb));
        assert_eq!(style::sidebar_accent(false), rgb(0x366ffb));
        assert_eq!(style::on_accent(), rgb(0xffffff));
        assert_eq!(blue.button_primary, Hsla::from(rgb(0x366ffb)));
        assert_eq!(blue.button_primary_foreground, Hsla::from(rgb(0xffffff)));
        assert_eq!(blue.ring, blue.primary);

        write(r##"{"mPrimary":"#abcdef","mOnPrimary":"#112233"}"##);
        assert_eq!(apply(&prefs), blue);
        let mut restarted = Prefs::load(&prefs_path).unwrap();
        assert_eq!(restarted.str(HIGHLIGHT), "blue");
        assert_eq!(apply(&restarted), blue);

        write("unfinished");
        choose(&mut restarted, "system");
        apply(&restarted);
        assert_eq!(style::accent(), rgb(0xabcdef));
        assert_eq!(style::on_accent(), rgb(0x112233));

        choose(&mut restarted, "blue");
        assert_eq!(apply(&restarted), blue);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(apply(&restarted), blue);
        choose(&mut restarted, "system");
        assert_eq!(apply(&restarted), original);
        assert_eq!(style::accent(), rgb(0x47cfff));
    }
}
