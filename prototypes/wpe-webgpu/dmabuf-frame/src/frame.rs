use std::ffi::{CString, c_char, c_int, c_void};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr::NonNull;

#[repr(C)]
#[derive(Debug)]
pub struct Metadata {
    fd: c_int,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub offset: u32,
    pub stride: u32,
    pub modifier: u64,
}

impl Metadata {
    fn layout_args(&self) -> [String; 6] {
        [
            self.format.to_string(),
            self.width.to_string(),
            self.height.to_string(),
            self.stride.to_string(),
            self.offset.to_string(),
            self.modifier.to_string(),
        ]
    }

    fn read_dma_buf_identity(&self) -> (libc::dev_t, libc::ino_t) {
        let mut state = std::mem::MaybeUninit::<libc::stat>::uninit();
        let result = unsafe { libc::fstat(self.fd, state.as_mut_ptr()) };
        assert_eq!(
            result,
            0,
            "fstat dma-buf: {}",
            std::io::Error::last_os_error()
        );
        let state = unsafe { state.assume_init() };
        (state.st_dev, state.st_ino)
    }
}

unsafe extern "C" {
    fn open_render_node(path: *const c_char, major: *mut u32, minor: *mut u32) -> c_int;
    fn allocate_frame(fd: c_int, width: u32, height: u32, metadata: *mut Metadata) -> *mut c_void;
    fn destroy_frame(frame: *mut c_void);
    fn egl_read_frame(fd: c_int, metadata: *const Metadata, pixels: *mut u8) -> c_int;
}

pub struct RenderNode {
    fd: OwnedFd,
    pub major: u32,
    pub minor: u32,
}

impl RenderNode {
    pub fn open(path: &str) -> Self {
        let path = CString::new(path).expect("invalid node path");
        let (mut major, mut minor) = (0, 0);
        let raw_fd = unsafe { open_render_node(path.as_ptr(), &mut major, &mut minor) };
        assert!(raw_fd >= 0, "cannot open DRM render node");
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        println!("DRM render node {path:?}: {major}:{minor}");
        Self { fd, major, minor }
    }

    fn open_independent(&self, path: &str) -> Self {
        // A fresh open creates an independent DRM file description and GPU handles.
        let node = Self::open(path);
        assert_eq!((node.major, node.minor), (self.major, self.minor));
        node
    }
}

pub struct Frame<'a> {
    handle: NonNull<c_void>,
    node: &'a RenderNode,
    pub metadata: Metadata,
}

impl<'a> Frame<'a> {
    pub fn allocate(node: &'a RenderNode) -> Self {
        let mut metadata = std::mem::MaybeUninit::<Metadata>::uninit();
        let handle = unsafe {
            allocate_frame(
                node.fd.as_raw_fd(),
                super::WIDTH,
                super::HEIGHT,
                metadata.as_mut_ptr(),
            )
        };
        let handle = NonNull::new(handle).expect("GBM allocation failed");
        let metadata = unsafe { metadata.assume_init() };
        let frame = Self {
            handle,
            node,
            metadata,
        };
        assert_eq!(
            (frame.metadata.width, frame.metadata.height),
            (super::WIDTH, super::HEIGHT)
        );
        println!("exported {:?}", frame.metadata);
        frame
    }

    pub fn duplicate_fd(&self) -> OwnedFd {
        // The C frame owns this fd for the duration of the borrow.
        let borrowed = unsafe { BorrowedFd::borrow_raw(self.metadata.fd) };
        borrowed
            .try_clone_to_owned()
            .expect("duplicate dma-buf fd for Vulkan")
    }

    pub fn read_pixels(&self) -> Vec<u8> {
        let mut pixels = vec![0; (self.metadata.width * self.metadata.height * 4) as usize];
        let result = unsafe {
            egl_read_frame(
                self.node.fd.as_raw_fd(),
                &self.metadata,
                pixels.as_mut_ptr(),
            )
        };
        assert_eq!(result, 0, "EGL consumer failed");
        pixels
    }

    pub fn check_external_consumer(&self, executable: &Path, render_path: &str, rgba: [u8; 4]) {
        let render_node = self.node.open_independent(render_path);
        let dma_fd = self.duplicate_fd();
        let child_fds = [render_node.fd.as_raw_fd(), dma_fd.as_raw_fd()];
        let expected = format!("0x{:08x}", u32::from_be_bytes(rgba));
        let args = self.metadata.layout_args().into_iter().chain([expected]);
        run_child(executable, child_fds, args);
    }

    pub fn present_pair(&self, second: &Frame<'_>, executable: &Path, render_path: &str) {
        assert!(
            std::ptr::eq(self.node, second.node),
            "different producer render nodes"
        );
        let layout = self.metadata.layout_args();
        assert_eq!(
            layout,
            second.metadata.layout_args(),
            "different frame layouts"
        );
        assert_ne!(
            self.metadata.read_dma_buf_identity(),
            second.metadata.read_dma_buf_identity(),
            "frames alias the same dma-buf"
        );
        let render_node = self.node.open_independent(render_path);
        let first_fd = self.duplicate_fd();
        let second_fd = second.duplicate_fd();
        let child_fds = [
            render_node.fd.as_raw_fd(),
            first_fd.as_raw_fd(),
            second_fd.as_raw_fd(),
        ];
        run_child(executable, child_fds, layout);
    }
}

fn run_child<const N: usize>(
    executable: &Path,
    child_fds: [c_int; N],
    args: impl IntoIterator<Item = String>,
) {
    assert!(child_fds.iter().all(|&fd| fd >= 3));
    let mut command = Command::new(executable);
    command.args(child_fds.map(|fd| fd.to_string())).args(args);
    // Only fcntl runs after fork and before exec. The parent and all other
    // child processes retain CLOEXEC on the descriptors.
    unsafe {
        command.pre_exec(move || {
            for fd in child_fds {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let status = command.status().expect("execute independent consumer");
    assert!(status.success(), "{executable:?} exited with {status}");
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        unsafe { destroy_frame(self.handle.as_ptr()) };
    }
}
