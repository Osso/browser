//! Attach files in an isolated world that CLI eval and page scripts cannot access.
use crate::shared_tab::upload::Upload;
use std::sync::mpsc::SyncSender;
use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-cli-upload";

pub(in crate::engine) fn install(manager: &wpe_webkit::UserContentManager) {
    use wpe_webkit::{UserContentInjectedFrames, UserScript, UserScriptInjectionTime};
    manager.add_script(&UserScript::for_world(
        concat!(
            "globalThis.attachFiles = ",
            include_str!("../../../assets/upload.js"),
            ";"
        ),
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        WORLD,
        &[],
        &[],
    ));
}

pub(super) fn execute(
    view: &WebView,
    allowed: &str,
    upload: Upload,
    reply: SyncSender<Result<String, String>>,
) {
    let args = glib::VariantDict::new(None);
    args.insert("allowed", allowed);
    args.insert("target", upload.target.as_str());
    args.insert(
        "files",
        serde_json::Value::Array(upload.files).to_string().as_str(),
    );
    let pending = view.call_async_javascript_function_future(
        "return globalThis.attachFiles(allowed, target, files);",
        Some(&args.end()),
        Some(WORLD),
        None,
    );
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = pending
            .await
            .ok()
            .and_then(|v| v.to_json(0))
            .and_then(|s| serde_json::from_str::<String>(&s).ok())
            .ok_or_else(|| "unavailable".to_owned())
            .and_then(checked_reply);
        super::answer(&reply, result);
    });
}

fn checked_reply(text: String) -> Result<String, String> {
    if text == "ok" {
        return Ok(text);
    }
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| "unavailable")?;
    let error = match value["error"].as_str() {
        Some("file input not found") => "target not found",
        Some("file input target is not unique") => "ambiguous target",
        Some("invalid file input selector") => "invalid selector",
        Some("document origin changed") => "document changed",
        Some("file count does not match file input") => "file count does not match field",
        _ => "denied",
    };
    Err(error.into())
}
