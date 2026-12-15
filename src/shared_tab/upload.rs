//! `attach` reads caller-named local files. The signed capability for the
//! request authorizes the exact paths; no person selects or confirms them.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::PathBuf, time::Duration};

const MAX_FILES: usize = 16;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const UNAVAILABLE: &str = "file unavailable";

pub struct Upload {
    pub target: String,
    /// `{name, type, data}` with base64 data, in request order.
    pub files: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    target: String,
    files: Vec<PathBuf>,
}

pub(super) fn parse(argument: &str) -> Result<Upload, String> {
    let Request { target, files } =
        serde_json::from_str(argument).map_err(|_| "invalid argument")?;
    if target.trim().is_empty() {
        return Err("invalid argument".into());
    }
    if files.is_empty() {
        return Err("file count does not match field".into());
    }
    if files.len() > MAX_FILES {
        return Err("too many files".into());
    }
    if !files.iter().all(|path| path.is_absolute()) {
        return Err("file path must be absolute".into());
    }
    // Network-backed regular files can block even with O_NONBLOCK.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("upload-read".into())
        .spawn(move || {
            let _ = tx.send(read_files(&files, MAX_BYTES));
        })
        .map_err(|_| UNAVAILABLE)?;
    let files = rx.recv_timeout(READ_TIMEOUT).map_err(|_| UNAVAILABLE)??;
    Ok(Upload { target, files })
}

fn read_files(paths: &[PathBuf], mut remaining: u64) -> Result<Vec<Value>, String> {
    let mut result = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(UNAVAILABLE)?;
        // O_NONBLOCK keeps a FIFO from blocking open; the type check rejects it.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| UNAVAILABLE)?;
        let metadata = file.metadata().map_err(|_| UNAVAILABLE)?;
        if !metadata.is_file() {
            return Err(UNAVAILABLE.into());
        }
        if metadata.len() > remaining {
            return Err("files exceed size limit".into());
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

    fn argument(files: &[&std::path::Path]) -> String {
        json!({"target":"#f","files":files}).to_string()
    }

    #[test]
    fn reads_named_files_in_order_and_follows_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("fixture.txt");
        let second = dir.path().join("second.bin");
        std::fs::write(&first, b"abc").unwrap();
        std::fs::write(&second, b"").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&first, &link).unwrap();
        let upload = parse(&argument(&[&first, &second, &link])).unwrap();
        assert_eq!(upload.target, "#f");
        let names: Vec<_> = upload.files.iter().map(|f| f["name"].clone()).collect();
        assert_eq!(names, ["fixture.txt", "second.bin", "link.txt"]);
        assert_eq!(
            upload.files[0],
            json!({"name":"fixture.txt","type":"text/plain","data":"YWJj"})
        );
        assert_eq!(upload.files[2]["data"], "YWJj");
    }

    #[test]
    fn rejects_relative_missing_special_and_excess_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.txt");
        std::fs::write(&path, b"abc").unwrap();
        let fifo = dir.path().join("fifo");
        let missing = dir.path().join("missing");
        let fifo_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: mkfifo reads a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) }, 0);
        let relative = std::path::Path::new("fixture.txt");
        for (files, error) in [
            (vec![relative], "file path must be absolute"),
            (vec![], "file count does not match field"),
            (vec![path.as_path(); MAX_FILES + 1], "too many files"),
            (vec![dir.path()], UNAVAILABLE),
            (vec![fifo.as_path()], UNAVAILABLE),
            (vec![missing.as_path()], UNAVAILABLE),
        ] {
            assert_eq!(parse(&argument(&files)).err().as_deref(), Some(error));
        }
        assert_eq!(
            read_files(&[path.clone(), path], 5).unwrap_err(),
            "files exceed size limit"
        );
        for invalid in [
            r##"{"target":" ","files":["/x"]}"##,
            r##"{"target":"#f","files":["/x"],"extra":1}"##,
            r##"{"target":"#f"}"##,
        ] {
            assert_eq!(parse(invalid).err().as_deref(), Some("invalid argument"));
        }
    }
}
