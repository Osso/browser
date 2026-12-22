//! Process diagnostics for the shared libwayland connection.

use std::io;
use std::num::NonZeroI32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

use wayland_sys::{client::wayland_client_handle, ffi_dispatch};

use super::WaylandObject;

/// Time for GPUI to save the session and quit after its display fails.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

static STARTED: OnceLock<Instant> = OnceLock::new();
static CLIENT_ID_HIGH_WATER: AtomicU32 = AtomicU32::new(0);
static DISPLAY_FAILURE_LOGGED: Once = Once::new();

pub(crate) fn record_process_start() {
    STARTED.get_or_init(Instant::now);
}

pub(super) fn record_client_id(id: u32) {
    CLIENT_ID_HIGH_WATER.fetch_max(id, Ordering::Relaxed);
}

/// # Safety
/// `display` must point to GPUI's live `wl_display`.
pub(crate) unsafe fn display_failure_errno(display: WaylandObject) -> Option<NonZeroI32> {
    let client = wayland_client_handle();
    let display = display.0 as *mut _;
    // SAFETY: The caller keeps the display live. Libwayland locks its error state.
    let errno = unsafe { ffi_dispatch!(client, wl_display_get_error, display) };
    if let Some(errno) = NonZeroI32::new(errno) {
        return Some(errno);
    }
    // A flush can fail with EPIPE before libwayland stores a fatal read error.
    // SAFETY: The same live display owns this FD.
    let fd = unsafe { ffi_dispatch!(client, wl_display_get_fd, display) };
    if poll_for_hangup(fd) {
        NonZeroI32::new(libc::EPIPE)
    } else {
        None
    }
}

fn poll_for_hangup(fd: std::os::fd::RawFd) -> bool {
    let hangup = libc::POLLHUP | libc::POLLRDHUP;
    let mut poll_fd = libc::pollfd {
        fd,
        events: hangup,
        revents: 0,
    };
    // SAFETY: poll reads and writes one initialized pollfd without retaining it.
    let ready = unsafe { libc::poll(&mut poll_fd, 1, 0) };
    ready > 0 && poll_fd.revents & hangup != 0
}

/// For threads other than GPUI's: the process normally ends during the wait, because GPUI
/// also detects the failure, saves the session and quits.
pub(super) fn exit_unless_gpui_quits(errno: NonZeroI32) -> ! {
    log_display_failure(errno);
    std::thread::sleep(QUIT_TIMEOUT);
    exit_display_failure(errno)
}

pub(crate) fn exit_display_failure(errno: NonZeroI32) -> ! {
    log_display_failure(errno);
    // SAFETY: _exit ends the process without returning. Unlike exit, it does not run the
    // graphics driver's exit handlers while other threads still use the driver.
    unsafe { libc::_exit(1) }
}

fn log_display_failure(errno: NonZeroI32) {
    // GPUI and the presenter can detect the same fatal error independently.
    DISPLAY_FAILURE_LOGGED.call_once(|| {
        let error = io::Error::from_raw_os_error(errno.get());
        log_diagnostics(
            &format!("shared Wayland display failed: {error}"),
            Some(errno.get()),
        );
    });
}

pub(super) fn log_diagnostics(failure: &str, errno: Option<i32>) {
    let sampled_client_id_high_water = CLIENT_ID_HIGH_WATER.load(Ordering::Relaxed);
    let open_fds = std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count().saturating_sub(1)); // Exclude read_dir's FD.
    let vm_rss_kib = read_vm_rss_kib();
    let uptime_ms = STARTED.get().map(|start| start.elapsed().as_millis());
    eprintln!(
        "browser: {failure}; errno={errno:?} sampled_client_id_high_water={sampled_client_id_high_water} open_fds={open_fds:?} vm_rss_kib={vm_rss_kib:?} uptime_ms={uptime_ms:?}"
    );
}

fn read_vm_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    rss.split_whitespace().next()?.parse().ok()
}
