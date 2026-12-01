//! Pause and resume media elements that were playing in the top document.

use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-media";
const PAUSE: &str = r#"
    globalThis.browserPausedMedia = Array.from(document.querySelectorAll('audio, video'))
        .filter(media => !media.paused && !media.ended);
    for (const media of globalThis.browserPausedMedia) media.pause();
    void 0;
"#;
const RESUME: &str = r#"
    for (const media of globalThis.browserPausedMedia ?? []) {
        if (media.isConnected) media.play().catch(() => {});
    }
    globalThis.browserPausedMedia = [];
    void 0;
"#;

pub(super) fn set_media_paused(view: &WebView, paused: bool) {
    let script = if paused { PAUSE } else { RESUME };
    view.evaluate_javascript(
        script,
        Some(WORLD),
        None,
        gio::Cancellable::NONE,
        |result| {
            if let Err(error) = result {
                log::warn!("set tab media playback: {error}");
            }
        },
    );
}
