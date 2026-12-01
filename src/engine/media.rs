//! Controls only media elements playing in the current document.

use futures::channel::oneshot;
use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-tab-media";
const PAUSE: &str = r#"
const playing = [...document.querySelectorAll('audio, video')]
    .filter(media => !media.paused && !media.ended);
for (const media of playing) media.pause();
globalThis.browserPausedMedia = playing;
return { paused: playing.length > 0, candidates: playing.length };
"#;
const RESUME: &str = r#"
const recorded = globalThis.browserPausedMedia ?? [];
const paused = recorded.filter(media => media.isConnected && media.paused);
const outcomes = await Promise.allSettled(paused.map(media => media.play()));
globalThis.browserPausedMedia = paused.filter((_, index) => outcomes[index].status === 'rejected');
return {
    paused: globalThis.browserPausedMedia.length > 0,
    recorded: recorded.length,
    candidates: paused.length,
    failures: outcomes.filter(result => result.status === 'rejected').map(result => String(result.reason)),
};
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
            .map_err(|error| format!("Change page media playback: {error}"))
            .and_then(|value| {
                log::debug!("tab media pause={pause}: {:?}", value.to_json(0));
                value
                    .object_get_property("paused")
                    .map(|paused| paused.to_boolean())
                    .ok_or_else(|| "WebKit returned no media playback state.".to_owned())
            });
        let _ = reply.send(result);
    });
}
