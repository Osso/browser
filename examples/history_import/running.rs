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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fake_process(root: &Path, name: &str, comm: &[u8], environ: Option<&[u8]>) -> PathBuf {
        let process = root.join(name);
        fs::create_dir(&process).unwrap();
        fs::write(process.join("comm"), comm).unwrap();
        if let Some(environ) = environ {
            fs::write(process.join("environ"), environ).unwrap();
        }
        std::os::unix::fs::symlink(root.join("work"), process.join("cwd")).unwrap();
        process
    }

    #[test]
    fn detects_browsers_by_their_resolved_history_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let history = root.join("work/data/browser/history.jsonl");
        fs::create_dir_all(history.parent().unwrap()).unwrap();
        fs::write(&history, "").unwrap();
        let home_history = root.join("home/.local/share/browser/history.jsonl");
        fs::create_dir_all(home_history.parent().unwrap()).unwrap();
        fs::write(&home_history, "").unwrap();
        let output = history.canonicalize().unwrap();
        let home = format!("HOME={}\0XDG_DATA_HOME=\0", root.join("home").display());

        for (index, (comm, environ, expected)) in [
            (
                &b"browser\n"[..],
                Some(&b"HOME=/missing\0XDG_DATA_HOME=data\0"[..]),
                true,
            ),
            (b"browser\n", Some(home.as_bytes()), false),
            (b"browser\n", Some(b"XDG_DATA_HOME=elsewhere\0"), false),
            (b"browser\n", Some(b"PATH=/usr/bin\0"), false),
            (b"browser\n", None, false),
            (b"firefox\n", Some(b"XDG_DATA_HOME=data\0"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let process = fake_process(root, &index.to_string(), comm, environ);
            assert_eq!(
                uses_history_file(&process, &output).unwrap(),
                expected,
                "{comm:?} {environ:?}"
            );
        }
        let home_process = fake_process(root, "home-browser", b"browser\n", Some(home.as_bytes()));
        let home_output = home_history.canonicalize().unwrap();
        assert!(uses_history_file(&home_process, &home_output).unwrap());
    }
}
