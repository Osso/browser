//! Controls only media elements playing in the current document.

use futures::channel::oneshot;
use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-tab-media";
const PAUSE: &str = r#"
const playing = [...document.querySelectorAll('audio, video')]
    .filter(media => !media.paused && !media.ended);
for (const media of playing) media.pause();
globalThis.browserPausedMedia = playing;
return playing.length > 0;
"#;
const RESUME: &str = r#"
const paused = (globalThis.browserPausedMedia ?? [])
    .filter(media => media.isConnected && media.paused);
const outcomes = await Promise.allSettled(paused.map(media => media.play()));
globalThis.browserPausedMedia = paused.filter((_, index) => outcomes[index].status === 'rejected');
return globalThis.browserPausedMedia.length > 0;
"#;

pub(super) fn request_pause(
    view: &WebView,
    pause: bool,
    reply: oneshot::Sender<Result<bool, String>>,
) {
    let script = if pause { PAUSE } else { RESUME };
    let pending = view.call_async_javascript_function_future(script, None, Some(WORLD), None);
    glib::MainContext::default().spawn_local(async move {
        let result = pending
            .await
            .map(|value| value.to_boolean())
            .map_err(|error| format!("Change page media playback: {error}"));
        let _ = reply.send(result);
    });
}
