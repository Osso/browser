pub mod bookmarks;
mod browser;
mod engine;
mod enpass;
mod history;
mod input;
mod page;
mod prefs;
mod presenter;
mod settings;
mod stats;
mod tabs;
mod wpe_display;

use gpui_kit::*;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("browser=info"))
        .init();
    let mut profile = Some(load_profile());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            initialize_app(cx);
            open_browser_window(profile.take().expect("one window"), cx);
        });
}

fn load_profile() -> (prefs::Prefs, history::History) {
    let prefs =
        prefs::Prefs::load(prefs::Prefs::default_path()).unwrap_or_else(|error| exit(&error));
    let history = history::History::default_path()
        .and_then(history::History::open)
        .unwrap_or_else(|error| exit(&error));
    (prefs, history)
}

fn initialize_app(cx: &mut App) {
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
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

fn open_browser_window(profile: (prefs::Prefs, history::History), cx: &mut App) {
    let options = browser_window_options(cx);
    if let Err(error) = gpui_kit::open_window(options, cx, |window, cx| {
        let display =
            page::wayland_display(window).unwrap_or_else(|error| exit(&format!("{error:#}")));
        let (engine, events) = engine::Engine::start(browser::container_count(), display);
        let (prefs, history) = profile;
        cx.new(|cx| browser::Browser::new(engine, events, prefs, history, window, cx))
    }) {
        exit(&format!("open window: {error:#}"));
    }
}

fn exit(error: &str) -> ! {
    eprintln!("browser: {error}");
    std::process::exit(1);
}
