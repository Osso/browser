//! Bind the input in an isolated world that CLI eval and page scripts cannot access.
use crate::shared_tab::upload::Operation;
use std::sync::mpsc::SyncSender;
use wpe_webkit::{WebView, WebViewExt as _};

const WORLD: &str = "browser-cli-upload";

pub(in crate::engine) fn install(manager: &wpe_webkit::UserContentManager) {
    use wpe_webkit::{UserContentInjectedFrames, UserScript, UserScriptInjectionTime};
    manager.add_script(&UserScript::for_world(
        concat!(
            "globalThis.prepareOrAttach = ",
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
    op: Operation,
    reply: SyncSender<Result<String, String>>,
) {
    let args = glib::VariantDict::new(None);
    args.insert("allowed", allowed);
    let (target, nonce) = match op {
        Operation::Prepare { target, nonce } => {
            args.insert("operation", "prepare");
            args.insert("origin", "");
            args.insert("files", "[]");
            (target, nonce)
        }
        Operation::Attach {
            target,
            nonce,
            origin,
            files,
        } => {
            if origin != allowed {
                return super::answer(&reply, Err("document changed".into()));
            }
            args.insert("operation", "attach");
            args.insert("origin", origin.as_str());
            args.insert(
                "files",
                serde_json::Value::Array(files).to_string().as_str(),
            );
            (target, nonce)
        }
    };
    args.insert("target", target.as_str());
    args.insert("nonce", nonce.as_str());
    let pending = view.call_async_javascript_function_future(
        "return globalThis.prepareOrAttach(operation, allowed, target, nonce, origin, files);",
        Some(&args.end()),
        Some(WORLD),
        None,
    );
    let allowed = allowed.to_owned();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = pending
            .await
            .ok()
            .and_then(|v| v.to_json(0))
            .and_then(|s| serde_json::from_str::<String>(&s).ok())
            .ok_or_else(|| "unavailable".to_owned())
            .and_then(|s| checked_reply(s, &allowed));
        super::answer(&reply, result);
    });
}

fn checked_reply(text: String, allowed: &str) -> Result<String, String> {
    if text == "ok" {
        return Ok(text);
    }
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| "unavailable")?;
    if value["origin"] == allowed && value["multiple"].is_boolean() {
        return Ok(text);
    }
    let error = match value["error"].as_str() {
        Some("file input not found") => "target not found",
        Some("file input target is not unique") => "ambiguous target",
        Some("invalid file input selector") => "invalid selector",
        Some("upload target is stale" | "document origin changed") => "document changed",
        _ => "denied",
    };
    Err(error.into())
}
