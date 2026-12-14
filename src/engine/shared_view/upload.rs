//! File-input preparation and attachment in a dedicated isolated world.
//!
//! The bound input node and its one-use nonce live only in this world's
//! script state. File names and bytes are passed to the page script as call
//! parameters and are never logged or included in result text.

use base64::Engine as _;
use wpe_webkit::WebViewExt as _;

use crate::shared_tab::upload::Operation;

// Upload state is deliberately separate from the shared-view and eval worlds.
const WORLD: &str = "browser-cli-upload";
const SCRIPT: &str = concat!(
    "return ",
    include_str!("../../../assets/upload.js"),
    "(operation, allowed, target, nonce, origin, files);"
);

#[derive(Clone, Copy)]
enum Kind {
    Prepare,
    Attach,
}

/// Bind (prepare) or attach files to (attach) the file input matching the
/// operation target. `allowed` is the committed origin `view` must still be
/// on; the page re-checks it before acting.
pub(super) fn execute(
    view: &wpe_webkit::WebView,
    allowed: &str,
    op: crate::shared_tab::upload::Operation,
    reply: std::sync::mpsc::SyncSender<Result<String, String>>,
) {
    let committed = match super::committed_origin(view) {
        Ok(origin) if origin == allowed => origin,
        Ok(_) => {
            return super::answer(
                &reply,
                Err("current page origin does not match the allowed origin".into()),
            );
        }
        Err(error) => return super::answer(&reply, Err(error)),
    };

    let (kind, target, nonce, origin, files) = match op {
        Operation::Prepare { target, nonce } => {
            (Kind::Prepare, target, nonce, String::new(), String::new())
        }
        Operation::Attach {
            target,
            nonce,
            origin,
            files,
        } => match validated_files_json(&files) {
            Ok(files) => (Kind::Attach, target, nonce, origin, files),
            Err(error) => return super::answer(&reply, Err(error)),
        },
    };
    if target.is_empty() {
        return super::answer(&reply, Err("file input selector is required".into()));
    }
    if nonce.is_empty() {
        return super::answer(&reply, Err("upload nonce is required".into()));
    }
    if matches!(kind, Kind::Attach) && origin.is_empty() {
        return super::answer(&reply, Err("upload origin is required".into()));
    }

    let args = glib::VariantDict::new(None);
    args.insert("allowed", committed.as_str());
    args.insert(
        "operation",
        match kind {
            Kind::Prepare => "prepare",
            Kind::Attach => "attach",
        },
    );
    args.insert("target", target.as_str());
    args.insert("nonce", nonce.as_str());
    args.insert("origin", origin.as_str());
    args.insert("files", files.as_str());
    let pending =
        view.call_async_javascript_function_future(SCRIPT, Some(&args.end()), Some(WORLD), None);
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = pending
            .await
            .map_err(|_| "upload operation failed".to_owned())
            .and_then(|value| {
                value
                    .to_json(0)
                    .ok_or_else(|| "upload page returned no result".to_owned())
            })
            .and_then(|json| {
                serde_json::from_str::<serde_json::Value>(json.as_str())
                    .map_err(|_| "upload page returned an invalid result".to_owned())
            })
            .and_then(|value| upload_result(kind, value));
        super::answer(&reply, result);
    });
}

/// Serialize attach files after checking their shape. Error text stays fixed
/// so no file name or content can reach a reply or a log.
fn validated_files_json(files: &[serde_json::Value]) -> Result<String, String> {
    if files.is_empty() {
        return Err("no files to attach".into());
    }
    for file in files {
        let valid = file
            .get("name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| !name.is_empty())
            && file
                .get("type")
                .and_then(serde_json::Value::as_str)
                .is_some()
            && file
                .get("data")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|data| {
                    base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .is_ok()
                });
        if !valid {
            return Err("upload files are invalid".into());
        }
    }
    serde_json::to_string(files).map_err(|_| "upload files are invalid".to_owned())
}

fn upload_result(kind: Kind, value: serde_json::Value) -> Result<String, String> {
    let text = value
        .as_str()
        .ok_or_else(|| "upload page returned a non-string result".to_owned())?;
    if matches!(kind, Kind::Attach) && text == "ok" {
        return Ok("ok".to_owned());
    }
    let parsed: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| "upload page returned an invalid result".to_owned())?;
    if let Some(error) = parsed.get("error").and_then(serde_json::Value::as_str) {
        return Err(sanitize_upload_error(error));
    }
    match kind {
        Kind::Prepare => {
            let valid = parsed
                .get("origin")
                .and_then(serde_json::Value::as_str)
                .is_some()
                && parsed
                    .get("multiple")
                    .and_then(serde_json::Value::as_bool)
                    .is_some();
            if valid {
                Ok(text.to_owned())
            } else {
                Err("upload page returned an invalid result".into())
            }
        }
        Kind::Attach => Err("upload page returned an invalid result".into()),
    }
}

/// Only the upload script's fixed messages reach the caller. Anything else,
/// including text a page might forge, collapses to one generic error.
fn sanitize_upload_error(error: &str) -> String {
    const KNOWN: &[&str] = &[
        "document origin changed",
        "upload nonce is invalid",
        "unsupported upload operation",
        "file input selector is required",
        "invalid file input selector",
        "file input not found",
        "file input target is not unique",
        "file input form is invalid",
        "upload target is stale",
        "upload origin changed",
        "file input form is cross-origin",
        "file input changed since prepare",
        "file count does not match file input",
        "upload files are invalid",
        "upload file data is invalid",
        "failed to attach files to file input",
    ];
    if KNOWN.contains(&error) {
        error.to_owned()
    } else {
        "upload operation failed".to_owned()
    }
}
