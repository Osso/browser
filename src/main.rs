mod app_id;
mod automation;
#[cfg(feature = "bookmarks")]
pub mod bookmarks;
#[cfg(not(feature = "bookmarks"))]
#[path = "bookmarks_disabled.rs"]
pub mod bookmarks;
mod browser;
mod browser_app;
mod ca_store;
mod closed_tabs;
mod colors;
#[cfg(feature = "containers")]
pub mod containers;
#[cfg(not(feature = "containers"))]
#[path = "containers_disabled.rs"]
pub mod containers;
pub mod engine;
mod enpass;
#[cfg(feature = "history")]
pub mod history;
#[cfg(not(feature = "history"))]
#[path = "history_disabled.rs"]
pub mod history;
mod input;
mod page;
mod panel_layout;
mod prefs;
mod presenter;
#[cfg(test)]
mod rule_parser_fuzz;
mod security_key;
mod session;
mod settings;
mod shared_tab;
mod stats;
mod tabs;
mod wpe_display;

pub use app_id::APP_ID;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gio::prelude::SettingsExt as _;
use gpui_kit::*;

fn launch_options(args: Vec<String>) -> anyhow::Result<bool> {
    for arg in &args {
        anyhow::ensure!(
            !arg.starts_with('-')
                || matches!(arg.as_str(), "--" | "--automation" | ca_store::ENTERED),
            "unknown option or invalid combination; see --help"
        );
    }
    automation::take_flag(args)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!(
            "Usage: {APP_ID} [--automation] [URL]\n  --automation  Use a disposable profile\n  -h, --help    Show this help"
        );
        #[cfg(feature = "panels")]
        if APP_ID == "browser" {
            println!(
                "  --processes   Print live desktop WPE processes and tabs as JSON, then exit"
            );
        }
        return;
    }
    #[cfg(feature = "panels")]
    if APP_ID == "browser" && args == ["--processes"] {
        return shared_tab::processes::print_snapshot().unwrap_or_else(|e| exit(&format!("{e:#}")));
    }
    let automation = launch_options(args).unwrap_or_else(|e| exit(&format!("{e:#}")));
    ca_store::enter_browser_trust_namespace(automation).unwrap_or_else(|e| exit(&format!("{e:#}")));
    #[cfg(feature = "panels")]
    let mut desktop = (!automation && APP_ID == "browser")
        .then(shared_tab::desktop::prepare)
        .transpose()
        .unwrap_or_else(|e| exit(&format!("desktop links: {e:#}")));
    let automation_profile = automation
        .then(|| automation::Profile::create().unwrap_or_else(|e| exit(&format!("{e:#}"))));
    presenter::failure::record_process_start();
    initialize_environment();
    let mut profile = Some(load_profile(automation_profile));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            let profile = profile.take().expect("one profile");
            initialize_app(profile.prefs.clone(), cx);
            #[cfg(feature = "panels")]
            let desktop = desktop.take();
            cx.spawn(async move |cx| {
                browser_app::start(profile, cx)
                    .await
                    .unwrap_or_else(|error| exit(&format!("{error:#}")));
                #[cfg(feature = "panels")]
                if let Some(launch) = desktop {
                    launch
                        .start(cx)
                        .await
                        .unwrap_or_else(|error| exit(&format!("desktop link: {error:#}")));
                }
            })
            .detach();
        });
}

fn initialize_environment() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("browser=info"))
        .init();
    let text_scale = read_desktop_text_scale(gio::SettingsSchemaSource::default());
    browser::style::initialize_text_scale(text_scale);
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

#[derive(Clone)]
struct Profile {
    _automation_profile: Option<automation::Profile>,
    prefs: Rc<RefCell<prefs::Prefs>>,
    #[cfg(feature = "history")]
    history: Rc<RefCell<history::History>>,
    containers: Arc<containers::Containers>,
    session_path: PathBuf,
}

fn load_profile(automation_profile: Option<automation::Profile>) -> Profile {
    if let Err(error) = session::close_profile_to_other_users() {
        log::error!("{error:#}");
    }
    let prefs_path = prefs::Prefs::default_path();
    #[cfg(feature = "containers")]
    let containers_path = prefs_path.with_file_name("containers.toml");
    let prefs = prefs::Prefs::load(prefs_path).unwrap_or_else(|error| exit(&error));
    #[cfg(not(feature = "containers"))]
    let containers = Arc::new(containers::Containers::default());
    #[cfg(feature = "containers")]
    let containers = containers::Containers::load_or_create(&containers_path)
        .map(Arc::new)
        .unwrap_or_else(|error| exit(&error));
    #[cfg(feature = "history")]
    let history = history::History::default_path()
        .and_then(history::History::open)
        .unwrap_or_else(|error| exit(&error));
    Profile {
        _automation_profile: automation_profile,
        prefs: Rc::new(RefCell::new(prefs)),
        #[cfg(feature = "history")]
        history: Rc::new(RefCell::new(history)),
        containers,
        session_path: session::default_path().unwrap_or_else(|error| exit(&format!("{error:#}"))),
    }
}

fn initialize_app(prefs: Rc<RefCell<prefs::Prefs>>, cx: &mut App) {
    gpui_kit::init(cx);
    browser::style::read_system_scheme();
    browser::style::apply_color_scheme(&prefs.borrow(), cx);
    browser::style::follow_accent(prefs.clone(), cx);
    browser::bind_keys(prefs, cx);
}

fn browser_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Browser".into()),
            ..Default::default()
        }),
        app_id: Some(APP_ID.into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        ..Default::default()
    }
}

fn exit(error: &str) -> ! {
    eprintln!("browser: {error}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::{launch_options, read_desktop_text_scale};

    #[test]
    fn desktop_launch_allows_url_separator_but_not_diagnostics() {
        let url = "https://example.org/".to_string();
        assert!(!launch_options(vec!["--".into(), url.clone()]).unwrap());
        assert!(launch_options(vec!["--processes".into(), url]).is_err());
    }

    #[test]
    fn missing_settings_schema_source_uses_normal_text_scale() {
        assert_eq!(read_desktop_text_scale(None), 1.0);
    }
}
