pub mod bookmarks;
mod browser;
pub mod containers;
pub mod engine;
mod enpass;
pub mod history;
mod input;
mod page;
mod panel_layout;
mod prefs;
mod presenter;
mod session;
mod settings;
mod stats;
mod tabs;
mod wpe_display;

use std::path::PathBuf;
use std::sync::Arc;

use gio::prelude::SettingsExt as _;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("browser=info"))
        .init();
    let text_scale = read_desktop_text_scale(gio::SettingsSchemaSource::default());
    browser::style::initialize_text_scale(text_scale);
    let mut profile = Some(load_profile());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            initialize_app(cx);
            open_browser_window(profile.take().expect("one window"), cx);
        });
}

fn read_desktop_text_scale(source: Option<gio::SettingsSchemaSource>) -> f64 {
    const SCHEMA: &str = "org.gnome.desktop.interface";
    const KEY: &str = "text-scaling-factor";
    let Some(schema) = source.and_then(|source| source.lookup(SCHEMA, true)) else {
        return 1.0;
    };
    let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
    settings.double(KEY)
}

struct Profile {
    prefs: prefs::Prefs,
    history: history::History,
    containers: Arc<containers::Containers>,
    session_path: PathBuf,
}

fn load_profile() -> Profile {
    let prefs_path = prefs::Prefs::default_path();
    let containers_path = prefs_path.with_file_name("containers.toml");
    let prefs = prefs::Prefs::load(prefs_path).unwrap_or_else(|error| exit(&error));
    let containers = containers::Containers::load_or_create(&containers_path)
        .map(Arc::new)
        .unwrap_or_else(|error| exit(&error));
    let history = history::History::default_path()
        .and_then(history::History::open)
        .unwrap_or_else(|error| exit(&error));
    Profile {
        prefs,
        history,
        containers,
        session_path: session::default_path().unwrap_or_else(|error| exit(&format!("{error:#}"))),
    }
}

fn initialize_app(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::global_mut(cx).font_size = browser::style::rem_size();
    browser::bind_keys(cx);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

fn browser_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Browser".into()),
            ..Default::default()
        }),
        app_id: Some("browser".into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        ..Default::default()
    }
}

fn open_browser_window(profile: Profile, cx: &mut App) {
    let options = browser_window_options(cx);
    let saved = read_previous_window(&profile);
    if let Err(error) = gpui_kit::open_window(options, cx, |window, cx| {
        let display =
            page::wayland_display(window).unwrap_or_else(|error| exit(&format!("{error:#}")));
        let (engine, events) = engine::Engine::start(profile.containers.clone(), display);
        cx.new(|cx| browser::Browser::new(engine, events, profile, saved, window, cx))
    }) {
        exit(&format!("open window: {error:#}"));
    }
}

fn read_previous_window(profile: &Profile) -> Option<session::WindowSession> {
    if !profile.prefs.bool("session.restore") {
        return None;
    }
    match session::SessionFile::read(&profile.session_path) {
        Ok(saved) => saved.and_then(|file| file.windows.into_iter().next()),
        Err(error) => {
            log::error!("read browser session: {error:#}");
            None
        }
    }
}

fn exit(error: &str) -> ! {
    eprintln!("browser: {error}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::read_desktop_text_scale;

    #[test]
    fn missing_settings_schema_source_uses_normal_text_scale() {
        assert_eq!(read_desktop_text_scale(None), 1.0);
    }
}
