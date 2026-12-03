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
        // A fresh open creates an independent DRM file, not a duplicate of the
        // producer's GBM file description and per-file GPU object handles.
        let render_node = RenderNode::open(render_path);
        assert_eq!(
            (render_node.major, render_node.minor),
            (self.node.major, self.node.minor)
        );
        let dma_fd = self.duplicate_fd();
        let child_fds = [render_node.fd.as_raw_fd(), dma_fd.as_raw_fd()];
        assert!(child_fds.iter().all(|&fd| fd >= 3));
        let mut command = Command::new(executable);
        command.args(self.consumer_args(child_fds, rgba));
        // Only fcntl runs after fork and before exec. The parent and all other
        // child processes retain CLOEXEC on both descriptors.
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
        let status = command.status().expect("execute independent EGL consumer");
        assert!(
            status.success(),
            "independent EGL consumer exited with {status}"
        );
    }

    fn consumer_args(&self, fds: [c_int; 2], rgba: [u8; 4]) -> [String; 9] {
        let m = &self.metadata;
        [
            fds[0].to_string(),
            fds[1].to_string(),
            m.format.to_string(),
            m.width.to_string(),
            m.height.to_string(),
            m.stride.to_string(),
            m.offset.to_string(),
            m.modifier.to_string(),
            format!("0x{:08x}", u32::from_be_bytes(rgba)),
        ]
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        unsafe { destroy_frame(self.handle.as_ptr()) };
    }
}
