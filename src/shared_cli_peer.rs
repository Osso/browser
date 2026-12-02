//! Restrict the credential verb to the installed CLI; same UID alone is not enough.
use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::{fs::MetadataExt, net::UnixStream};
use std::path::{Path, PathBuf};

pub(super) fn is_installed_cli(stream: &UnixStream) -> bool {
    let Some(home) = std::env::home_dir() else {
        return false;
    };
    peer_matches(stream, &home.join(".cargo/bin/browser-cli")).unwrap_or(false)
}

fn peer_matches(stream: &UnixStream, installed: &Path) -> std::io::Result<bool> {
    let credentials: libc::ucred = socket_option(stream, libc::SO_PEERCRED)?;
    if credentials.pid <= 0 || credentials.uid != unsafe { libc::geteuid() } {
        return Ok(false);
    }
    let raw: libc::c_int = socket_option(stream, libc::SO_PEERPIDFD)?;
    // SO_PEERPIDFD returns a new owned descriptor referring to the connecting process.
    let pidfd = unsafe { File::from_raw_fd(raw) };
    let identity = fs::read_to_string(format!("/proc/self/fdinfo/{}", pidfd.as_raw_fd()))?;
    if identity.lines().find_map(|s| {
        s.strip_prefix("Pid:")
            .and_then(|v| v.trim().parse::<i32>().ok())
    }) != Some(credentials.pid)
    {
        return Ok(false);
    }
    let pinned = File::open(installed)?;
    let expected = pinned.metadata()?;
    if !expected.is_file() || expected.uid() != credentials.uid || expected.mode() & 0o022 != 0 {
        return Ok(false);
    }
    let actual = fs::metadata(
        PathBuf::from("/proc")
            .join(credentials.pid.to_string())
            .join("exe"),
    )?;
    let mut poll = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    Ok(actual.dev() == expected.dev()
        && actual.ino() == expected.ino()
        && unsafe { libc::poll(&mut poll, 1, 0) } == 0)
}

fn socket_option<T>(stream: &UnixStream, option: i32) -> std::io::Result<T> {
    let mut result = std::mem::MaybeUninit::<T>::uninit();
    let mut size = std::mem::size_of::<T>() as libc::socklen_t;
    // Private callers select only the exact kernel type for these two SOL_SOCKET options.
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            result.as_mut_ptr().cast(),
            &mut size,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    if size as usize != std::mem::size_of::<T>() {
        return Err(std::io::Error::other("invalid socket option length"));
    }
    Ok(unsafe { result.assume_init() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caller_must_be_the_registered_executable() {
        let (_client, server) = UnixStream::pair().unwrap();
        assert!(peer_matches(&server, &std::env::current_exe().unwrap()).unwrap());
        let unregistered = tempfile::NamedTempFile::new().unwrap();
        assert!(!peer_matches(&server, unregistered.path()).unwrap());
    }
}
