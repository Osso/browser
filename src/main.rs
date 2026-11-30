mod browser;
mod engine;
mod input;
mod page;
mod settings;
mod stats;

use gpui_kit::*;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("browser=info"))
        .init();
    let (engine, events) = engine::Engine::start(browser::container_count());
    let mut engine = Some((engine, events));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            browser::bind_keys(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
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
            };
            let (engine, events) = engine.take().expect("application runs once");
            if let Err(error) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| browser::Browser::new(engine, events, window, cx))
            }) {
                eprintln!("browser: open window: {error:#}");
                std::process::exit(1);
            }
        });
}
