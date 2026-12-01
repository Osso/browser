use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use anyhow::{Context as _, Result, bail};

use crate::history::access::profile_history_path;

const ESRCH: i32 = 3;

// The lock also covers startup races, but previously built browsers do not take it.
pub fn refuse_running_browser(output: &Path) -> Result<()> {
    for entry in fs::read_dir("/proc").context("look for running browsers in /proc")? {
        let process = entry.context("read process entry")?.path();
        let pid = process.file_name().unwrap_or_default().as_encoded_bytes();
        if pid.iter().all(u8::is_ascii_digit) && uses_history_file(&process, output)? {
            bail!(
                "browser PID {} is using {}; close the browser before importing",
                String::from_utf8_lossy(pid),
                output.display()
            );
        }
    }
    Ok(())
}

fn uses_history_file(process: &Path, output: &Path) -> Result<bool> {
    let Some(name) = read_process_file(&process.join("comm"))? else {
        return Ok(false);
    };
    if name != b"browser\n" {
        return Ok(false);
    }
    let Some(env) = read_process_file(&process.join("environ"))? else {
        return Ok(false);
    };
    let Some(path) = profile_history_path(
        env_value(&env, b"XDG_DATA_HOME="),
        env_value(&env, b"HOME="),
    ) else {
        return Ok(false);
    };
    let resolved = if path.is_absolute() {
        path
    } else {
        process.join("cwd").join(path)
    };
    match resolved.canonicalize() {
        Ok(path) => Ok(path == output),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => {
            Err(error).with_context(|| format!("resolve browser history {}", resolved.display()))
        }
    }
}

fn read_process_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if process_unavailable(&error) => Ok(None),
        Err(error) => {
            Err(error).with_context(|| format!("read browser process info {}", path.display()))
        }
    }
}

fn process_unavailable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied
    ) || error.raw_os_error() == Some(ESRCH)
}

fn env_value(env: &[u8], prefix: &[u8]) -> Option<OsString> {
    let value = env
        .split(|byte| *byte == 0)
        .find_map(|field| field.strip_prefix(prefix))?;
    Some(OsStr::from_bytes(value).to_owned())
}
