//! Bounded native file picking for page uploads.
//!
//! The page never supplies paths. [`pick`] opens the system file chooser
//! through the xdg-desktop-portal FileChooser interface (ashpd), shows the
//! destination origin in the dialog title, and treats the user's explicit
//! accept in that native dialog as approval to share the selected files
//! with that origin. ashpd's file_chooser surface has no separate
//! confirmation primitive within the enabled features (`async-io`,
//! `file_chooser`), so no second dialog is shown; the origin-bearing title
//! plus the "Share" accept action are the native confirmation.
//!
//! Everything is bounded: at most 16 files and 16 MiB in aggregate inside
//! one 120-second budget covering the dialog and the snapshot reads.
//! Cancellation (caller disconnect, timeout, user cancel) and every other
//! failure collapse to the sanitized errors used elsewhere in
//! `shared_tab`: `denied` for an invalid origin or a user-cancelled dialog,
//! `unavailable` for everything else (portal failure, timeout, disconnect,
//! limit breach, non-regular file, read error). Portal, D-Bus, and
//! filesystem error details are never returned to the caller.

use crate::shared_tab::caller_connected;
use ashpd::Error as AshpdError;
use ashpd::desktop::{
    ResponseError,
    file_chooser::{FileChooserProxy, SelectedFiles},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};
use url::Url;

const DENIED: &str = "denied";
const UNAVAILABLE: &str = "unavailable";

/// Hard bound for the whole pick: portal dialog plus snapshot reads.
const PICK_TIMEOUT: Duration = Duration::from_secs(120);
/// Bound for the availability probe; callers never block longer than this.
const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_FILES: usize = 16;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const READ_CHUNK: usize = 64 * 1024;
const WATCH_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy)]
struct Limits {
    max_files: usize,
    max_total_bytes: usize,
}

const LIMITS: Limits = Limits {
    max_files: MAX_FILES,
    max_total_bytes: MAX_TOTAL_BYTES,
};

/// Returns true only if the FileChooser portal answers its version property
/// within [`PROBE_TIMEOUT`]. Never opens a dialog, so it is safe to call
/// before advertising the upload capability. A false result means
/// "unavailable or unconfirmed right now", not a permanent capability bit.
pub(super) fn available() -> bool {
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("upload-picker-probe".into())
        .spawn(move || {
            let _ = sender.send(probe_file_chooser());
        });
    if spawned.is_err() {
        return false;
    }
    receiver.recv_timeout(PROBE_TIMEOUT).unwrap_or(false)
}

/// Asks the user to pick file(s) to share with `origin` in the native
/// chooser and returns bounded content snapshots
/// (`{name, data (standard base64), type}` per file). Runs the dialog on a
/// dedicated worker thread bounded by [`PICK_TIMEOUT`]; if the caller
/// disconnects first, the dialog is abandoned.
pub(super) fn pick(
    origin: &str,
    multiple: bool,
    caller: &UnixStream,
) -> Result<Vec<Value>, String> {
    let origin = normalize_origin(origin)?;
    if !caller_connected(caller) {
        return Err(DENIED.into());
    }
    let deadline = Instant::now() + PICK_TIMEOUT;
    let caller = caller.try_clone().map_err(|_| UNAVAILABLE.to_string())?;
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("upload-picker".into())
        .spawn(move || {
            let _ = sender.send(run_pick(origin, multiple, &caller, deadline));
        })
        .map_err(|_| UNAVAILABLE.to_string())?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    receiver
        .recv_timeout(remaining)
        .map_err(|_| UNAVAILABLE.to_string())?
}

fn run_pick(
    origin: String,
    multiple: bool,
    caller: &UnixStream,
    deadline: Instant,
) -> Result<Vec<Value>, String> {
    if !caller_connected(caller) {
        return Err(UNAVAILABLE.into());
    }
    let watch = Arc::new(CancelWatch::default());
    let watcher_caller = caller.try_clone().map_err(|_| UNAVAILABLE.to_string())?;
    let watcher_watch = Arc::clone(&watch);
    std::thread::Builder::new()
        .name("upload-picker-watch".into())
        .spawn(move || watch_caller(&watcher_caller, deadline, &watcher_watch))
        .map_err(|_| UNAVAILABLE.to_string())?;

    let outcome = futures::executor::block_on(async move {
        let mut dialog = Box::pin(run_dialog(origin, multiple));
        let abort_watch = Arc::clone(&watch);
        let mut aborted = Box::pin(futures::future::poll_fn(move |cx| {
            *abort_watch
                .waker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cx.waker().clone());
            if abort_watch.stop.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }));
        match futures::future::select(&mut dialog, &mut aborted).await {
            futures::future::Either::Left((result, _)) => result,
            futures::future::Either::Right(_) => Err(DENIED.to_string()),
        }
    });
    watch.done.store(true, Ordering::Release);
    // A watcher abort (disconnect or deadline) folds to unavailable; only a
    // dialog-side cancel stays denied.
    let uris = match outcome {
        Err(error) if error == DENIED && watch.stop.load(Ordering::Acquire) => {
            return Err(UNAVAILABLE.into());
        }
        result => result?,
    };
    if !caller_connected(caller) || Instant::now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    let paths = uris
        .iter()
        .map(|uri| file_uri_path(uri))
        .collect::<Result<Vec<_>, _>>()?;
    if paths.is_empty() || (!multiple && paths.len() != 1) {
        return Err(UNAVAILABLE.into());
    }
    snapshot_files(&paths, LIMITS, deadline)
}

#[derive(Default)]
struct CancelWatch {
    stop: AtomicBool,
    done: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

fn watch_caller(caller: &UnixStream, deadline: Instant, watch: &CancelWatch) {
    while !watch.done.load(Ordering::Acquire) {
        if !caller_connected(caller) || Instant::now() >= deadline {
            watch.stop.store(true, Ordering::Release);
            if let Some(waker) = watch
                .waker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
            {
                waker.wake_by_ref();
            }
            return;
        }
        std::thread::sleep(WATCH_INTERVAL);
    }
}

fn probe_file_chooser() -> bool {
    futures::executor::block_on(probe()).unwrap_or(false)
}

async fn probe() -> Option<bool> {
    let connection = ashpd::zbus::Connection::session().await.ok()?;
    let proxy = FileChooserProxy::with_connection(connection).await.ok()?;
    let version: u32 = proxy.get_property("version").await.ok()?;
    Some(version >= 1)
}

async fn run_dialog(origin: String, multiple: bool) -> Result<Vec<String>, String> {
    // A dedicated connection per pick: dropping it (on abort) tears down the
    // portal request and its dialog.
    let connection = ashpd::zbus::Connection::session()
        .await
        .map_err(|_| UNAVAILABLE.to_string())?;
    let title = format!("Choose file(s) to share with {origin}");
    let request = SelectedFiles::open_file()
        .title(title.as_str())
        .accept_label("Share")
        .modal(true)
        .multiple(multiple)
        .directory(false)
        .connection(Some(connection))
        .send()
        .await
        .map_err(map_portal_error)?;
    let selected = request.response().map_err(map_portal_error)?;
    let uris: Vec<String> = selected
        .uris()
        .iter()
        .map(|uri| uri.as_str().to_owned())
        .collect();
    if uris.is_empty() {
        return Err(DENIED.into());
    }
    Ok(uris)
}

fn map_portal_error(error: AshpdError) -> String {
    match error {
        AshpdError::Response(ResponseError::Cancelled) => DENIED.into(),
        _ => UNAVAILABLE.into(),
    }
}

fn snapshot_files(
    paths: &[PathBuf],
    limits: Limits,
    deadline: Instant,
) -> Result<Vec<Value>, String> {
    if paths.len() > limits.max_files {
        return Err(UNAVAILABLE.into());
    }
    let mut total = 0usize;
    let mut snapshots = Vec::with_capacity(paths.len());
    for path in paths {
        snapshots.push(snapshot_file(path, &mut total, limits, deadline)?);
    }
    Ok(snapshots)
}

fn snapshot_file(
    path: &Path,
    total: &mut usize,
    limits: Limits,
    deadline: Instant,
) -> Result<Value, String> {
    let name = safe_basename(path)?;
    let linked = std::fs::symlink_metadata(path).map_err(|_| UNAVAILABLE.to_string())?;
    if linked.file_type().is_symlink() || !linked.is_file() {
        return Err(UNAVAILABLE.into());
    }
    if Instant::now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    // O_NOFOLLOW refuses a symlink swapped in after the lstat above;
    // O_NONBLOCK keeps open from hanging on special files (already refused
    // by the regular-file check, this is belt and braces). Regular-file
    // reads do not block, so a WouldBlock here is awaited only until the
    // deadline.
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| UNAVAILABLE.to_string())?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; READ_CHUNK];
    loop {
        if Instant::now() >= deadline {
            return Err(UNAVAILABLE.into());
        }
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => {
                let budget = limits.max_total_bytes.saturating_sub(*total);
                if bytes.len() + count > budget {
                    return Err(UNAVAILABLE.into());
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    let opened = file.metadata().map_err(|_| UNAVAILABLE.to_string())?;
    if !opened.is_file()
        || opened.dev() != linked.dev()
        || opened.ino() != linked.ino()
        || opened.len() != bytes.len() as u64
    {
        return Err(UNAVAILABLE.into());
    }
    *total += bytes.len();
    Ok(json!({
        "name": name,
        "data": STANDARD.encode(&bytes),
        "type": mime_type(&name),
    }))
}

fn safe_basename(path: &Path) -> Result<String, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| UNAVAILABLE.to_string())?;
    if name.is_empty() || name == "." || name == ".." || name.contains('\0') {
        return Err(UNAVAILABLE.into());
    }
    Ok(name.to_owned())
}

fn file_uri_path(uri: &str) -> Result<PathBuf, String> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or_else(|| UNAVAILABLE.to_string())?;
    let (host, raw_path) = match rest.find('/') {
        Some(_) if rest.starts_with('/') => ("", rest),
        Some(index) => (&rest[..index], &rest[index..]),
        None => return Err(UNAVAILABLE.into()),
    };
    if !host.is_empty() && host != "localhost" {
        return Err(UNAVAILABLE.into());
    }
    if raw_path.contains('?') || raw_path.contains('#') {
        return Err(UNAVAILABLE.into());
    }
    let decoded = percent_decode_path(raw_path)?;
    if !decoded.starts_with('/')
        || decoded.contains('\0')
        || decoded.split('/').any(|part| part == "..")
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(PathBuf::from(decoded))
}

fn percent_decode_path(raw: &str) -> Result<String, String> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = |position: usize| {
                bytes
                    .get(position)
                    .and_then(|byte| (*byte as char).to_digit(16))
                    .ok_or_else(|| UNAVAILABLE.to_string())
            };
            let byte = (hex(index + 1)? * 16 + hex(index + 2)?) as u8;
            // Encoded separators and NUL never appear in portal file URIs;
            // decoding one would change which file the path names.
            if byte == b'/' || byte == 0 {
                return Err(UNAVAILABLE.into());
            }
            decoded.push(byte);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| UNAVAILABLE.to_string())
}

fn normalize_origin(origin: &str) -> Result<String, String> {
    if origin.is_empty() || origin.len() > 512 || origin.chars().any(char::is_control) {
        return Err(DENIED.into());
    }
    let url = Url::parse(origin).map_err(|_| DENIED.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none_or(|host| host.is_empty())
    {
        return Err(DENIED.into());
    }
    // Only the canonical serialized origin is accepted (no path, query,
    // fragment, userinfo, or default-port spelling).
    if url.origin().ascii_serialization() != origin {
        return Err(DENIED.into());
    }
    Ok(origin.to_owned())
}

fn mime_type(name: &str) -> String {
    let Some(dot) = name.rfind('.') else {
        return String::new();
    };
    if dot == 0 || dot + 1 == name.len() {
        return String::new();
    }
    let mime = match name[dot + 1..].to_ascii_lowercase().as_str() {
        "txt" | "text" | "log" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => return String::new(),
    };
    mime.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn future() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    #[test]
    fn reads_dummy_files_into_bounded_snapshots() {
        let directory = tempfile::tempdir().unwrap();
        let text = directory.path().join("hello.txt");
        fs::write(&text, b"hello picker").unwrap();
        let empty = directory.path().join("café.txt");
        fs::write(&empty, b"").unwrap();
        let snapshots = snapshot_files(&[text, empty], LIMITS, future()).unwrap();
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0]["name"], "hello.txt");
        assert_eq!(snapshots[0]["data"], "aGVsbG8gcGlja2Vy");
        assert_eq!(snapshots[0]["type"], "text/plain");
        assert_eq!(
            STANDARD
                .decode(snapshots[0]["data"].as_str().unwrap())
                .unwrap(),
            b"hello picker"
        );
        assert_eq!(snapshots[1]["name"], "café.txt");
        assert_eq!(snapshots[1]["data"], "");
    }

    #[test]
    fn enforces_file_count_and_aggregate_limits() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("a.txt");
        let second = directory.path().join("b.txt");
        fs::write(&first, b"12345").unwrap();
        fs::write(&second, b"12345").unwrap();
        let one_file = Limits {
            max_files: 1,
            max_total_bytes: 1024,
        };
        assert_eq!(
            snapshot_files(&[first.clone(), second.clone()], one_file, future()).unwrap_err(),
            UNAVAILABLE
        );
        let four_bytes = Limits {
            max_files: 16,
            max_total_bytes: 4,
        };
        assert_eq!(
            snapshot_files(&[first.clone()], four_bytes, future()).unwrap_err(),
            UNAVAILABLE
        );
        let exact = Limits {
            max_files: 16,
            max_total_bytes: 5,
        };
        assert!(snapshot_files(&[first], exact, future()).is_ok());
        assert_eq!(
            snapshot_files(&[], LIMITS, future()).unwrap(),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn rejects_symlinks_and_non_regular_files() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target.txt");
        fs::write(&target, b"data").unwrap();
        let link = directory.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            snapshot_files(&[link], LIMITS, future()).unwrap_err(),
            UNAVAILABLE
        );
        let fifo = directory.path().join("pipe");
        let fifo_c = std::ffi::CString::new(fifo.display().to_string()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        assert_eq!(
            snapshot_files(&[fifo], LIMITS, future()).unwrap_err(),
            UNAVAILABLE
        );
    }

    #[test]
    fn rejects_missing_files_and_expired_deadlines() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.txt");
        assert_eq!(
            snapshot_files(&[missing], LIMITS, future()).unwrap_err(),
            UNAVAILABLE
        );
        let present = directory.path().join("present.txt");
        fs::write(&present, b"x").unwrap();
        let past = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        assert_eq!(
            snapshot_files(&[present], LIMITS, past).unwrap_err(),
            UNAVAILABLE
        );
    }

    #[test]
    fn decodes_only_plain_file_uris() {
        assert_eq!(
            file_uri_path("file:///tmp/a%20b.txt").unwrap(),
            PathBuf::from("/tmp/a b.txt")
        );
        assert_eq!(
            file_uri_path("file://localhost/tmp/x").unwrap(),
            PathBuf::from("/tmp/x")
        );
        for uri in [
            "https://example.com/x",
            "file://example.com/tmp/x",
            "file:///tmp/a%2Fb",
            "file:///tmp/../x",
            "file:///tmp/%zz",
            "file:relative",
            "file:///tmp/x?y=1",
        ] {
            assert_eq!(file_uri_path(uri).unwrap_err(), UNAVAILABLE, "{uri}");
        }
    }

    #[test]
    fn accepts_only_canonical_http_origins() {
        for origin in [
            "https://example.com",
            "http://localhost:8080",
            "https://example.com:8443",
            "http://127.0.0.1:3000",
        ] {
            assert_eq!(normalize_origin(origin).unwrap(), origin);
        }
        for origin in [
            "",
            "not a url",
            "ftp://example.com",
            "https://example.com/path",
            "https://example.com:443",
            "https://user@example.com",
            "https://example.com\nhttps://evil.test",
        ] {
            assert_eq!(normalize_origin(origin).unwrap_err(), DENIED, "{origin:?}");
        }
    }

    #[test]
    fn maps_known_extensions_and_leaves_the_rest_empty() {
        assert_eq!(mime_type("a.txt"), "text/plain");
        assert_eq!(mime_type("a.PNG"), "image/png");
        assert_eq!(mime_type("a.tar.gz"), "application/gzip");
        assert_eq!(mime_type("noext"), "");
        assert_eq!(mime_type(".hidden"), "");
        assert_eq!(mime_type("a.unknownext"), "");
    }

    #[test]
    fn pick_rejects_invalid_origin_and_dead_caller_without_a_dialog() {
        let (client, server) = UnixStream::pair().unwrap();
        assert_eq!(
            pick("https://example.com/path", false, &server).unwrap_err(),
            DENIED
        );
        drop(client);
        assert_eq!(
            pick("https://example.com", false, &server).unwrap_err(),
            DENIED
        );
    }

    #[test]
    fn available_is_bounded_by_the_probe_budget() {
        let started = Instant::now();
        let _ = available();
        // Generous slack over the 1s internal budget for loaded machines.
        assert!(started.elapsed() <= Duration::from_secs(2));
    }
}
