//! The message socket of an Osso engine process: one JSON value in each packet.

use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use serde::Deserialize;
use serde_json::Value;

/// The engine sends no longer message.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;

pub(super) struct Socket(OwnedFd);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Report {
    /// The file with this message holds the next pictures, one behind the other.
    Memory(MemorySize),
    /// The numbers of the memory and of the picture in it.
    Picture(u32, usize),
    State(State),
    /// The window whose page did not cancel the secondary press menu.
    ContextMenu(u32),
    /// A part of a text for the clipboard, and if more parts come.
    Copy(String, bool),
    /// The user wants to paste into the page.
    AskPaste,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub(super) struct MemorySize {
    pub number: u32,
    pub width: i32,
    pub height: i32,
    pub count: i32,
}

/// What the engine tells after each change.
#[derive(Debug, Deserialize)]
pub(super) struct State {
    /// The page in the window that the engine shows.
    #[serde(flatten)]
    pub page: PageState,
    pub window: u32,
    /// The numbers and the beginnings of the titles of all open windows.
    pub windows: Vec<(u32, String)>,
    /// The page waits for its answer.
    pub dialog: Option<Dialog>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(super) struct PageState {
    pub address: String,
    pub title: String,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub pointer_shape: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(super) struct Dialog {
    pub kind: DialogKind,
    pub message: String,
    /// The text that is in the field of a prompt at first.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DialogKind {
    Alert,
    Confirm,
    Prompt,
}

impl PageState {
    /// A page without a title shows its address, but only after it had the time to set one.
    pub fn shown_title(&self) -> Option<&str> {
        match (self.title.as_str(), self.is_loading) {
            ("", true) => None,
            ("", false) => Some(&self.address),
            (title, _) => Some(title),
        }
    }
}

impl Socket {
    /// Gives this end, and the one for the engine.
    pub fn pair() -> Result<(Self, OwnedFd)> {
        let mut ends: [RawFd; 2] = [0; 2];
        let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
        // SAFETY: `ends` has room for both descriptors, which get one owner each.
        unsafe {
            if libc::socketpair(libc::AF_UNIX, kind, 0, ends.as_mut_ptr()) < 0 {
                return Err(Error::last_os_error());
            }
            let [near, remote] = ends.map(|end| OwnedFd::from_raw_fd(end));
            Ok((Self(near), remote))
        }
    }

    /// Never waits, so an engine that hangs cannot stop Browser.
    pub fn send(&self, order: &Value) {
        let bytes = order.to_string();
        let flags = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
        // SAFETY: the bytes stay valid during the call.
        let sent = unsafe {
            libc::send(
                self.0.as_raw_fd(),
                bytes.as_ptr().cast(),
                bytes.len(),
                flags,
            )
        };
        if sent < 0 {
            log::warn!("osso engine: order not sent: {}", Error::last_os_error());
        }
    }

    /// Ends the engine and a waiting `receive`.
    pub fn close(&self) {
        // SAFETY: the descriptor is open.
        unsafe { libc::shutdown(self.0.as_raw_fd(), libc::SHUT_RDWR) };
    }

    pub fn receive(&self) -> Result<(Report, Option<File>)> {
        let mut bytes = vec![0_u8; MAX_MESSAGE_BYTES];
        let mut part = libc::iovec {
            iov_base: bytes.as_mut_ptr().cast(),
            iov_len: bytes.len(),
        };
        // Room for one descriptor, with the alignment of its header.
        let mut control = [0_u64; 4];
        // SAFETY: the header points to the buffers, and a received descriptor has no owner yet.
        let (length, flags, file) = unsafe {
            let mut header: libc::msghdr = std::mem::zeroed();
            header.msg_iov = &raw mut part;
            header.msg_iovlen = 1;
            header.msg_control = control.as_mut_ptr().cast();
            header.msg_controllen = size_of_val(&control);
            let length = libc::recvmsg(self.0.as_raw_fd(), &raw mut header, libc::MSG_CMSG_CLOEXEC);
            if length < 0 {
                return Err(Error::last_os_error());
            }
            (length as usize, header.msg_flags, received_file(&header))
        };
        if length == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
            return Err(Error::other("the message is too long"));
        }
        let report = serde_json::from_slice(&bytes[..length]).map_err(Error::other)?;
        Ok((report, file))
    }
}

/// # Safety
/// `header` must come from a `recvmsg` that succeeded, and its descriptor must have no owner.
unsafe fn received_file(header: &libc::msghdr) -> Option<File> {
    // SAFETY: the caller gives a header that the kernel has filled.
    unsafe {
        let first = libc::CMSG_FIRSTHDR(header);
        let is_file = !first.is_null()
            && (*first).cmsg_level == libc::SOL_SOCKET
            && (*first).cmsg_type == libc::SCM_RIGHTS;
        is_file.then(|| File::from_raw_fd(libc::CMSG_DATA(first).cast::<RawFd>().read_unaligned()))
    }
}
