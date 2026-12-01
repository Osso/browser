//! Pause and resume media elements in the main document and its same-origin frames.

use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-media";
// WebKit can discard an isolated world's globals between evaluations. A marker
// on the media element survives between clicks, but not across documents.
const CHANGE_PLAYBACK: &str = r#"
const marker = 'data-browser-paused-media';
const documents = [document];
const elements = [];
for (const source of documents) {
    elements.push(...source.querySelectorAll('audio, video'));
    for (const frame of source.querySelectorAll('iframe, frame')) {
        // WebKit returns null for cross-origin and sandboxed documents.
        if (frame.contentDocument) documents.push(frame.contentDocument);
    }
}
if (pause) {
    const playing = elements.filter(media => !media.paused && !media.ended);
    for (const media of playing) {
        media.setAttribute(marker, '');
        media.pause();
    }
    return { paused: playing.length > 0, candidates: playing.length };
}

const recorded = elements.filter(media => media.hasAttribute(marker));
const outcomes = await Promise.allSettled(recorded.map(async media => {
    if (media.paused) await media.play();
    media.removeAttribute(marker);
}));
const failures = outcomes.filter(result => result.status === 'rejected');
return { paused: failures.length > 0, candidates: recorded.length, failures: failures.length };
"#;

pub(super) fn set_media_paused(
    view: &WebView,
    pause: bool,
    respond: impl FnOnce(Result<bool, String>) + 'static,
) {
    let script = format!("const pause = {pause};\n{CHANGE_PLAYBACK}");
    let pending = view.call_async_javascript_function_future(&script, None, Some(WORLD), None);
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
        respond(result);
    });
}
