//! The portal, not the CLI, supplies the local file URIs. Its Share button
//! authorizes the destination shown in the native dialog's title.
use super::caller_connected;
use ashpd::desktop::{
    ResponseError,
    file_chooser::{FileChooserProxy, OpenFileRequest},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::future::{Either, select};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::PathBuf,
    time::{Duration, Instant},
};
use url::Url;

const MAX_FILES: usize = 16;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const UNAVAILABLE: &str = "unavailable";

pub(super) fn available() -> bool {
    let probe = async {
        let connection = ashpd::zbus::Connection::session().await.ok()?;
        let chooser = FileChooserProxy::with_connection(connection).await.ok()?;
        let version: u32 = chooser.get_property("version").await.ok()?;
        Some(version > 0)
    };
    matches!(
        futures::executor::block_on(select(
            Box::pin(probe),
            async_io::Timer::after(Duration::from_secs(1))
        )),
        Either::Left((Some(true), _))
    )
}

pub(super) fn pick(
    origin: &str,
    title: &str,
    multiple: bool,
    caller: &UnixStream,
) -> Result<Vec<Value>, String> {
    if !caller_connected(caller) || crate::enpass::origin_of(origin).as_deref() != Some(origin) {
        return Err("denied".into());
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    let cancel = async {
        while caller_connected(caller) && Instant::now() < deadline {
            async_io::Timer::after(Duration::from_millis(100)).await;
        }
    };
    let dialog = Box::pin(select_files(title, multiple));
    let paths = match futures::executor::block_on(select(dialog, Box::pin(cancel))) {
        Either::Left((result, _)) => result?,
        Either::Right(_) => return Err(UNAVAILABLE.into()),
    };
    if paths.is_empty() || paths.len() > MAX_FILES || (!multiple && paths.len() != 1) {
        return Err("denied".into());
    }
    if !caller_connected(caller) {
        return Err(UNAVAILABLE.into());
    }
    // Network-backed regular files can block even with O_NONBLOCK.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("upload-read".into())
        .spawn(move || {
            let _ = tx.send(snapshot(&paths, MAX_BYTES));
        })
        .map_err(|_| UNAVAILABLE)?;
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| UNAVAILABLE)?
}

async fn select_files(title: &str, multiple: bool) -> Result<Vec<PathBuf>, String> {
    let request = OpenFileRequest::default()
        .title(title)
        .accept_label("Share")
        .modal(true)
        .multiple(multiple)
        .directory(false)
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    let selected = request.response().map_err(|error| match error {
        ashpd::Error::Response(ResponseError::Cancelled) => "denied",
        _ => UNAVAILABLE,
    })?;
    selected
        .uris()
        .iter()
        .map(|uri| {
            let url = Url::parse(uri.as_str()).map_err(|_| UNAVAILABLE)?;
            url.to_file_path().map_err(|()| UNAVAILABLE.to_string())
        })
        .collect()
}

fn snapshot(paths: &[PathBuf], mut remaining: u64) -> Result<Vec<Value>, String> {
    let mut result = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(UNAVAILABLE)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| UNAVAILABLE)?;
        let metadata = file.metadata().map_err(|_| UNAVAILABLE)?;
        if !metadata.is_file() || metadata.len() > remaining {
            return Err(UNAVAILABLE.into());
        }
        let mut bytes = Vec::new();
        file.take(remaining + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| UNAVAILABLE)?;
        if bytes.len() as u64 != metadata.len() {
            return Err(UNAVAILABLE.into());
        }
        remaining -= metadata.len();
        let (kind, _) = gio::content_type_guess(Some(name), None);
        result.push(json!({"name":name,"type":kind.as_str(),"data":STANDARD.encode(bytes)}));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_limits_combined_size_and_rejects_links_and_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.txt");
        std::fs::write(&path, b"abc").unwrap();
        let files = snapshot(std::slice::from_ref(&path), 3).unwrap();
        assert_eq!(
            files,
            vec![json!({"name":"fixture.txt","type":"text/plain","data":"YWJj"})]
        );
        assert!(snapshot(&[path.clone(), path.clone()], 5).is_err());
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        for invalid in [link, dir.path().to_owned(), dir.path().join("missing")] {
            assert_eq!(snapshot(&[invalid], MAX_BYTES).unwrap_err(), UNAVAILABLE);
        }
    }
    #[test]
    #[ignore = "run only through scripts/upload_portal_check.py on its private D-Bus"]
    fn private_portal_selection() {
        assert_eq!(
            std::env::var("UPLOAD_TEST_BUS").unwrap(),
            std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()
        );
        let (_client, server) = UnixStream::pair().unwrap();
        assert!(available());
        let title = "Share files with https://fixture.test — Pi \"Fixture\" (\"s1\") — field \"file\", target \"#doc\"";
        let selected = pick("https://fixture.test", title, false, &server).unwrap();
        assert_eq!(selected[0]["name"], "synthetic.txt");
        assert_eq!(selected[0]["data"], "YWJj");
        assert!(pick("https://fixture.test", title, true, &server).is_err());
    }

    #[test]
    fn disconnected_caller_cannot_open_the_picker() {
        let (client, server) = UnixStream::pair().unwrap();
        drop(client);
        assert_eq!(
            pick("https://example.org", "disconnected", false, &server).unwrap_err(),
            "denied"
        );
    }
}
