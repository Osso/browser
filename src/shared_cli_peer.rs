//! Restrict the credential verb to the installed CLI; same UID alone is not enough.
use crate::enpass::{self, CliIdentity};
use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::{fs::MetadataExt, net::UnixStream};

pub(crate) struct CliCaller {
    stream: UnixStream,
    pub(crate) identity: CliIdentity,
    pidfd: File,
}

impl CliCaller {
    pub(super) fn authenticate(stream: &UnixStream) -> anyhow::Result<Self> {
        anyhow::ensure!(crate::APP_ID == "browser", "requires desktop Browser");
        let caller = Self::from_peer(stream)?;
        // Only Enpass, outside the TLS namespace, can inspect /proc/<pid>/exe.
        enpass::verify_cli(caller.identity)?;
        anyhow::ensure!(caller.connected(), "CLI disconnected during verification");
        Ok(caller)
    }

    pub(crate) fn connected(&self) -> bool {
        let mut poll = libc::pollfd {
            fd: self.pidfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll borrows one initialized descriptor for this nonblocking call.
        super::caller_connected(&self.stream) && unsafe { libc::poll(&mut poll, 1, 0) } == 0
    }

    #[cfg(test)]
    pub(crate) fn fixture(stream: &UnixStream) -> Self {
        Self::from_peer(stream).unwrap()
    }

    fn from_peer(stream: &UnixStream) -> anyhow::Result<Self> {
        let credentials: libc::ucred = socket_option(stream, libc::SO_PEERCRED)?;
        anyhow::ensure!(
            credentials.pid > 0 && credentials.uid == unsafe { libc::geteuid() },
            "invalid CLI peer"
        );
        let raw: libc::c_int = socket_option(stream, libc::SO_PEERPIDFD)?;
        // SO_PEERPIDFD returns a new owned descriptor referring to the connecting process.
        let pidfd = unsafe { File::from_raw_fd(raw) };
        let identity = fs::read_to_string(format!("/proc/self/fdinfo/{}", pidfd.as_raw_fd()))?;
        let pid = identity.lines().find_map(|s| {
            s.strip_prefix("Pid:")
                .and_then(|v| v.trim().parse::<i32>().ok())
        });
        anyhow::ensure!(pid == Some(credentials.pid), "CLI peer PID mismatch");
        let meta = pidfd.metadata()?;
        Ok(Self {
            stream: stream.try_clone()?,
            identity: CliIdentity {
                pid: credentials.pid,
                dev: meta.dev(),
                ino: meta.ino(),
            },
            pidfd,
        })
    }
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
    fn socket_caller_matches_independently_opened_live_pidfd() {
        let (client, server) = UnixStream::pair().unwrap();
        let caller = CliCaller::from_peer(&server).unwrap();
        let pid = std::process::id() as i32;
        // SAFETY: pidfd_open takes the current PID and no flags, returning an owned fd.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        assert!(fd >= 0);
        let meta = unsafe { File::from_raw_fd(fd as i32) }.metadata().unwrap();
        assert_eq!(caller.identity.pid, pid);
        assert_eq!(caller.identity.dev, meta.dev());
        assert_eq!(caller.identity.ino, meta.ino());
        assert!(caller.connected());
        drop(client);
        assert!(!caller.connected());
    }
}
