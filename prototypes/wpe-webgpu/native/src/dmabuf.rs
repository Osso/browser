//! Private, one-way Linux presentation handoff. No foreign fd import API.
use super::enums::{TEXTURE_FORMATS, decode, decode_optional};
use super::guard::{ffi, ffi_handle, scoped};
use super::texture::NativeTexture;
use super::{NativeAdapter, NativeDevice};
use ash::vk;
use std::ffi::{CStr, c_int, c_uint, c_void};
use std::fs::OpenOptions;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::ptr::NonNull;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use wgpu::hal::{self, api::Vulkan};

const ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const LINEAR: u64 = 0;
const GBM_BO_USE_RENDERING: u32 = 1 << 2;
const DRM_MAJOR: u32 = 226;
const DRM_RENDER_MINORS: std::ops::Range<u32> = 128..192;
const RENDER_ONLY: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT;
const RENDER_AND_COPY: wgpu::TextureUsages = RENDER_ONLY.union(wgpu::TextureUsages::COPY_SRC);
const HANDOFF_STATE: wgpu::TextureUses = wgpu::TextureUses::COLOR_TARGET;
const HANDOFF_LAYOUT: vk::ImageLayout = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;

// The same GBM allocation contract as dmabuf-frame/frame.c, without linking
// the proof's EGL readback or other harness code into the native library.
#[link(name = "gbm")]
unsafe extern "C" {
    fn gbm_create_device(fd: c_int) -> *mut c_void;
    fn gbm_device_destroy(device: *mut c_void);
    fn gbm_bo_create_with_modifiers2(
        device: *mut c_void,
        width: u32,
        height: u32,
        format: u32,
        modifiers: *const u64,
        count: c_uint,
        flags: u32,
    ) -> *mut c_void;
    fn gbm_bo_destroy(bo: *mut c_void);
    fn gbm_bo_get_plane_count(bo: *mut c_void) -> c_int;
    fn gbm_bo_get_format(bo: *mut c_void) -> u32;
    fn gbm_bo_get_width(bo: *mut c_void) -> u32;
    fn gbm_bo_get_height(bo: *mut c_void) -> u32;
    fn gbm_bo_get_modifier(bo: *mut c_void) -> u64;
    fn gbm_bo_get_offset(bo: *mut c_void, plane: c_int) -> u32;
    fn gbm_bo_get_stride_for_plane(bo: *mut c_void, plane: c_int) -> u32;
    fn gbm_bo_get_fd_for_plane(bo: *mut c_void, plane: c_int) -> c_int;
}

/// Kept for the life of the WebGPU device: creation loads the Mesa driver.
pub(crate) struct GbmDevice {
    handle: NonNull<c_void>,
    // Closed after `drop` destroys the handle that uses it.
    _node: OwnedFd,
}

impl GbmDevice {
    fn open(node: OwnedFd) -> Option<Self> {
        let handle = NonNull::new(unsafe { gbm_create_device(node.as_raw_fd()) })?;
        Some(Self {
            handle,
            _node: node,
        })
    }
}

impl Drop for GbmDevice {
    fn drop(&mut self) {
        unsafe { gbm_device_destroy(self.handle.as_ptr()) };
    }
}
struct GbmBo(NonNull<c_void>);
impl Drop for GbmBo {
    fn drop(&mut self) {
        unsafe { gbm_bo_destroy(self.0.as_ptr()) };
    }
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub struct FrameMetadata {
    pub fd: c_int,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub offset: u32,
    pub stride: u32,
    pub modifier: u64,
}

/// The dma-buf fd independently retains the allocation after the GBM BO dies.
pub(crate) struct Frame {
    fd: OwnedFd,
    metadata: FrameMetadata,
}

impl Frame {
    fn allocate(device: &GbmDevice, width: u32, height: u32, drm_format: u32) -> Option<Self> {
        let bo = GbmBo(NonNull::new(unsafe {
            gbm_bo_create_with_modifiers2(
                device.handle.as_ptr(),
                width,
                height,
                drm_format,
                &LINEAR,
                1,
                GBM_BO_USE_RENDERING,
            )
        })?);
        let metadata = bo.read_layout(width, height, drm_format)?;
        let fd = bo.export_fd()?;
        Some(Self { fd, metadata })
    }

    pub(crate) fn into_metadata(self) -> FrameMetadata {
        FrameMetadata {
            fd: self.fd.into_raw_fd(),
            ..self.metadata
        }
    }
}

impl GbmBo {
    fn read_layout(&self, width: u32, height: u32, drm_format: u32) -> Option<FrameMetadata> {
        let bo = self.0.as_ptr();
        if unsafe { gbm_bo_get_plane_count(bo) } != 1 {
            return None;
        }
        let metadata = unsafe {
            FrameMetadata {
                fd: -1,
                format: gbm_bo_get_format(bo),
                width: gbm_bo_get_width(bo),
                height: gbm_bo_get_height(bo),
                offset: gbm_bo_get_offset(bo, 0),
                stride: gbm_bo_get_stride_for_plane(bo, 0),
                modifier: gbm_bo_get_modifier(bo),
            }
        };
        let matches_layout = metadata.format == drm_format && metadata.modifier == LINEAR;
        let matches_size = (metadata.width, metadata.height) == (width, height);
        let valid_stride = metadata.stride >= width.checked_mul(4)?;
        (matches_layout && matches_size && valid_stride).then_some(metadata)
    }

    fn export_fd(&self) -> Option<OwnedFd> {
        let raw = unsafe { gbm_bo_get_fd_for_plane(self.0.as_ptr(), 0) };
        if raw < 0 {
            return None;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let result = unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) };
        (result == 0).then_some(fd)
    }
}

/// Shared by the texture, its views, and commands that use the target.
pub(crate) struct PresentState {
    destroyed: Arc<AtomicBool>,
    submitted: AtomicBool,
}

impl PresentState {
    pub(crate) fn new(destroyed: Arc<AtomicBool>) -> Self {
        Self {
            destroyed,
            submitted: AtomicBool::new(false),
        }
    }

    pub(crate) fn can_submit(&self) -> bool {
        !self.destroyed.load(Ordering::Relaxed)
    }

    // Called only after a successful queue submission with a stored color pass.
    pub(crate) fn did_submit(&self) {
        self.submitted.store(true, Ordering::Relaxed);
    }

    pub(crate) fn can_export(&self) -> bool {
        self.can_submit() && self.submitted.load(Ordering::Relaxed)
    }
}

fn duplicate_render_node(fd: c_int) -> Option<(OwnedFd, (u32, u32))> {
    let raw = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if raw < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut state = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(raw, state.as_mut_ptr()) } != 0 {
        return None;
    }
    let state = unsafe { state.assume_init() };
    let major = libc::major(state.st_rdev);
    let minor = libc::minor(state.st_rdev);
    let is_character = state.st_mode & libc::S_IFMT == libc::S_IFCHR;
    let is_render = major == DRM_MAJOR && DRM_RENDER_MINORS.contains(&minor);
    let access = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    let writable = access >= 0 && access & libc::O_ACCMODE == libc::O_RDWR;
    (is_character && is_render && writable).then_some((fd, (major, minor)))
}

fn query_render_node(adapter: &hal::vulkan::Adapter) -> Option<(u32, u32)> {
    let instance = adapter.shared_instance().raw_instance();
    let physical = adapter.raw_physical_device();
    let extensions = report("query Vulkan presentation extensions", unsafe {
        instance.enumerate_device_extension_properties(physical)
    })?;
    let supports = |name: &CStr| {
        extensions
            .iter()
            .any(|ext| ext.extension_name_as_c_str().ok() == Some(name))
    };
    if !supports(ash::ext::physical_device_drm::NAME)
        || !supports(ash::ext::queue_family_foreign::NAME)
    {
        return None;
    }
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    supported_render_node(&drm)
}

fn supported_render_node(drm: &vk::PhysicalDeviceDrmPropertiesEXT<'_>) -> Option<(u32, u32)> {
    if drm.has_render != vk::TRUE {
        return None;
    }
    let major = u32::try_from(drm.render_major).ok()?;
    let minor = u32::try_from(drm.render_minor).ok()?;
    let supported = major == DRM_MAJOR && DRM_RENDER_MINORS.contains(&minor);
    supported.then_some((major, minor))
}

fn open_present_device_for_adapter(adapter: &NativeAdapter) -> Option<NativeDevice> {
    let (_, minor) = {
        let hal = unsafe { adapter.adapter.as_hal::<Vulkan>() }?;
        query_render_node(&hal)?
    };
    let path = format!("/dev/dri/renderD{minor}");
    let node = report(
        &format!("open render node {path}"),
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(&path),
    )?;
    open_present_device(adapter, node.as_raw_fd())
}

fn open_present_device(adapter: &NativeAdapter, render_fd: c_int) -> Option<NativeDevice> {
    let (render_node, node) = duplicate_render_node(render_fd)?;
    let features = wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF;
    if !adapter.adapter.features().contains(features) {
        return None;
    }
    let desc = wgpu::DeviceDescriptor {
        required_features: features,
        ..Default::default()
    };
    let hal_device = {
        let hal = unsafe { adapter.adapter.as_hal::<Vulkan>() }?;
        if query_render_node(&hal)? != node {
            return None;
        }
        // The selected physical device was checked for the extension above.
        report("open Vulkan presentation device", unsafe {
            hal.open_with_callback(
                desc.required_features,
                &desc.required_limits,
                &desc.memory_hints,
                Some(Box::new(|args| {
                    args.extensions.push(ash::ext::queue_family_foreign::NAME)
                })),
            )
        })?
    };
    let (device, queue) = report("wrap Vulkan presentation device", unsafe {
        adapter
            .adapter
            .create_device_from_hal::<Vulkan>(hal_device, &desc)
    })?;
    Some(NativeDevice::from_parts(
        adapter,
        device,
        queue,
        Some(GbmDevice::open(render_node)?),
    ))
}

fn import_texture(
    device: &wgpu::Device,
    frame: &Frame,
    desc: &wgpu::TextureDescriptor<'_>,
) -> Option<wgpu::Texture> {
    let mut hal_usage = wgpu::TextureUses::COLOR_TARGET;
    if desc.usage.contains(wgpu::TextureUsages::COPY_SRC) {
        hal_usage |= wgpu::TextureUses::COPY_SRC;
    }
    let hal_desc = hal::TextureDescriptor {
        label: desc.label,
        size: desc.size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: desc.dimension,
        format: desc.format,
        usage: hal_usage,
        memory_flags: hal::MemoryFlags::empty(),
        view_formats: desc.view_formats.to_vec(),
    };
    let image = {
        let hal = unsafe { device.as_hal::<Vulkan>() }?;
        let m = &frame.metadata;
        let fd = report("duplicate dma-buf for Vulkan", frame.fd.try_clone())?;
        // This fd belongs to our fresh GBM allocation and matches the descriptor.
        report("Vulkan dma-buf import", unsafe {
            hal.texture_from_dmabuf_fd(fd, &hal_desc, m.modifier, m.stride.into(), m.offset.into())
        })?
    };
    // The imported image starts in VK_IMAGE_LAYOUT_UNDEFINED.
    Some(unsafe {
        device.create_texture_from_hal::<Vulkan>(image, desc, wgpu::TextureUses::UNINITIALIZED)
    })
}

fn create_texture(
    device: &NativeDevice,
    width: u32,
    height: u32,
    usage: wgpu::TextureUsages,
    format: wgpu::TextureFormat,
    view_format: Option<wgpu::TextureFormat>,
) -> Option<NativeTexture> {
    let drm_format = match format {
        wgpu::TextureFormat::Rgba8Unorm => ABGR8888,
        wgpu::TextureFormat::Bgra8Unorm => ARGB8888,
        _ => return None,
    };
    if view_format.is_some_and(|view| view != format.add_srgb_suffix()) {
        return None;
    }
    let gbm = device.gbm.as_ref()?;
    if usage != RENDER_ONLY && usage != RENDER_AND_COPY {
        return None;
    }
    let valid_dimension =
        |size| (1..=device.device.limits().max_texture_dimension_2d).contains(&size);
    if !device.identity.is_live() || !valid_dimension(width) || !valid_dimension(height) {
        return None;
    }
    let frame = Frame::allocate(gbm, width, height, drm_format)?;
    let desc = wgpu::TextureDescriptor {
        label: Some("GBM presentation target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: view_format.as_slice(),
    };
    let texture = import_texture(&device.device, &frame, &desc)?;
    submit_texture_commands(device, |encoder| clear_import(encoder, &texture))?;
    Some(NativeTexture::from_texture(device, texture, Some(frame)))
}

// Imported images have no wgpu initialization tracking. Clear every target
// before a load pass or copy can observe it. This is not a caller's stored pass.
fn clear_import(encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
    let view = texture.create_view(&Default::default());
    let attachment = wgpu::RenderPassColorAttachment {
        view: &view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            store: wgpu::StoreOp::Store,
        },
    };
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(attachment)],
        ..Default::default()
    });
}

fn submit_texture_commands(
    device: &NativeDevice,
    record: impl FnOnce(&mut wgpu::CommandEncoder),
) -> Option<wgpu::SubmissionIndex> {
    scoped(&device.device, || {
        let mut encoder = device.device.create_command_encoder(&Default::default());
        record(&mut encoder);
        device.queue.submit([encoder.finish()])
    })
}

pub(crate) fn transition_for_export(device: &NativeDevice, texture: &wgpu::Texture) -> Option<()> {
    let submission = submit_texture_commands(device, |encoder| {
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture,
                selector: None,
                state: HANDOFF_STATE,
            }),
        );
    })?;
    let poll = wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(10)),
    };
    let status = report(
        "wait for tracked handoff transition",
        device.device.poll(poll),
    )?;
    (status.wait_finished() && device.identity.is_live()).then_some(())
}

/// Caller has confirmed a stored color submission and waited for the tracked
/// handoff transition. The texture is invalidated and the queue is exclusive.
pub(crate) fn release_to_foreign(
    device: &wgpu::Device,
    texture: &wgpu::Texture,
) -> Result<(), ReleaseFailure> {
    let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or(ReleaseFailure::NotPending)?;
    let image = unsafe { texture.as_hal::<Vulkan>() }.ok_or(ReleaseFailure::NotPending)?;
    let family = hal.queue_family_index();
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
        .old_layout(HANDOFF_LAYOUT)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_queue_family_index(family)
        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .image(unsafe { image.raw_handle() })
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1),
        );
    // Same single-queue foreign release as dmabuf-frame/src/vulkan.rs.
    unsafe { submit_release(hal.raw_device(), hal.raw_queue(), family, barrier) }
}

#[derive(Debug)]
pub(crate) enum ReleaseFailure {
    NotPending,
    CompletionUnknown,
}

fn release_error(error: vk::Result) -> ReleaseFailure {
    eprintln!("WPE WebGPU dma-buf Vulkan foreign release: {error:?}");
    ReleaseFailure::NotPending
}

unsafe fn submit_release(
    raw: &ash::Device,
    queue: vk::Queue,
    family: u32,
    barrier: vk::ImageMemoryBarrier<'_>,
) -> Result<(), ReleaseFailure> {
    let pool_info = vk::CommandPoolCreateInfo::default().queue_family_index(family);
    let pool = unsafe { raw.create_command_pool(&pool_info, None) }.map_err(release_error)?;
    let result = unsafe { record_release(raw, pool, barrier) }.and_then(|command| {
        let commands = [command];
        let submit = vk::SubmitInfo::default().command_buffers(&commands);
        unsafe { raw.queue_submit(queue, &[submit], vk::Fence::null()) }
    });
    if let Err(error) = result {
        unsafe { raw.destroy_command_pool(pool, None) };
        return Err(release_error(error));
    }
    let waited = unsafe { raw.queue_wait_idle(queue) };
    match waited {
        Ok(()) => unsafe { raw.destroy_command_pool(pool, None) },
        Err(vk::Result::ERROR_DEVICE_LOST) => {
            unsafe { raw.destroy_command_pool(pool, None) };
            return Err(release_error(vk::Result::ERROR_DEVICE_LOST));
        }
        Err(error) => {
            // We cannot destroy a potentially still-in-flight pool or image.
            eprintln!("WPE WebGPU dma-buf foreign release completion unknown: {error:?}");
            return Err(ReleaseFailure::CompletionUnknown);
        }
    }
    Ok(())
}

unsafe fn record_release(
    raw: &ash::Device,
    pool: vk::CommandPool,
    barrier: vk::ImageMemoryBarrier<'_>,
) -> Result<vk::CommandBuffer, vk::Result> {
    let allocate = vk::CommandBufferAllocateInfo::default()
        .command_pool(pool)
        .command_buffer_count(1);
    let command = unsafe { raw.allocate_command_buffers(&allocate) }?[0];
    unsafe {
        raw.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())?;
        raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        raw.end_command_buffer(command)?;
    }
    Ok(command)
}

fn report<T, E: std::fmt::Debug>(operation: &str, result: Result<T, E>) -> Option<T> {
    result
        .map_err(|error| eprintln!("WPE WebGPU dma-buf {operation}: {error:?}"))
        .ok()
}

/// # Safety
/// Adapter must be live, render_fd must be a trusted borrowed DRM render fd.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_device_create(
    adapter: *const NativeAdapter,
    render_fd: c_int,
) -> *mut NativeDevice {
    ffi_handle(|| open_present_device(unsafe { adapter.as_ref() }?, render_fd))
}

/// # Safety
/// A non-null adapter must be live and borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_device_create_for_adapter(
    adapter: *const NativeAdapter,
) -> *mut NativeDevice {
    ffi_handle(|| open_present_device_for_adapter(unsafe { adapter.as_ref() }?))
}

/// # Safety
/// A non-null handle must be allocated and borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_device_is_live(device: *const NativeDevice) -> bool {
    unsafe { device.as_ref() }
        .is_some_and(|device| device.gbm.is_some() && device.identity.is_live())
}

/// # Safety
/// Device must be live; calls on this private device are serialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_texture_create(
    device: *const NativeDevice,
    width: u32,
    height: u32,
    usage: u32,
    format: u32,
    view_format: u32,
) -> *mut NativeTexture {
    ffi_handle(|| {
        create_texture(
            unsafe { device.as_ref() }?,
            width,
            height,
            wgpu::TextureUsages::from_bits(usage)?,
            decode(TEXTURE_FORMATS, format)?,
            decode_optional(TEXTURE_FORMATS, view_format)?,
        )
    })
}

/// # Safety
/// Non-null handles must remain allocated for this serialized call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_texture_is_live(
    device: *const NativeDevice,
    texture: *const NativeTexture,
) -> bool {
    let (Some(device), Some(texture)) = (unsafe { device.as_ref() }, unsafe { texture.as_ref() })
    else {
        return false;
    };
    texture
        .present_state()
        .is_some_and(|state| state.can_submit())
        && texture.for_device(&device.identity).is_some()
}

/// # Safety
/// Trusted internal caller exclusively owns the queue and texture operations.
/// Non-null pointers must be live, and out must point to writable metadata storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_dmabuf_texture_export_after_render(
    device: *const NativeDevice,
    texture: *mut NativeTexture,
    out: *mut FrameMetadata,
) -> bool {
    ffi(false, || {
        if out.is_null() {
            return None;
        }
        let device = unsafe { device.as_ref() }?;
        let texture = unsafe { texture.as_mut() }?;
        let metadata = texture.export_after_render(device)?;
        unsafe { out.write(metadata) };
        Some(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::pass::wpe_webgpu_render_pass_end;
    use crate::command::render::{wpe_webgpu_render_draw, wpe_webgpu_render_set_pipeline};
    use crate::command::*;
    use crate::enums::ABSENT;
    use crate::test_support::{
        self, DEFAULT_VIEW, attachment, begin_pass, encoder, finish, format, owned,
        pipeline_descriptor, read_texels, shader, stage, submit, target, texture_2d, view,
    };
    use crate::texture::*;
    use crate::{POWER_HIGH, wpe_webgpu_adapter_create, wpe_webgpu_device_create};
    use std::fs::File;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::ptr;

    const WIDTH: u32 = 96;
    const HEIGHT: u32 = 64;
    const RGBA8_UNORM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const BGRA8_UNORM: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
    const RGBA: [u8; 4] = [33, 101, 195, 135];
    const BGRA: [u8; 4] = [195, 101, 33, 135];
    // sRGB encoding of the draw shader's linear RGB, with unchanged alpha.
    const SRGB_RGBA: [u8; 4] = [101, 169, 227, 135];
    const SRGB_BGRA: [u8; 4] = [227, 169, 101, 135];
    const RED: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
    const EMPTY: FrameMetadata = FrameMetadata {
        fd: -1,
        format: 0,
        width: 0,
        height: 0,
        offset: 0,
        stride: 0,
        modifier: 0,
    };

    fn test_node_path() -> PathBuf {
        std::env::var_os("WPE_WEBGPU_TEST_RENDER_NODE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/dev/dri/renderD128"))
    }

    fn open_node() -> File {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(test_node_path())
            .unwrap()
    }

    fn adapter() -> Box<NativeAdapter> {
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "physical adapter required");
        unsafe { Box::from_raw(adapter) }
    }

    fn present_device(adapter: &NativeAdapter) -> Box<NativeDevice> {
        let node = open_node();
        let ptr = unsafe { wpe_webgpu_dmabuf_device_create(adapter, node.as_raw_fd()) };
        assert!(!ptr.is_null(), "presentation device required");
        let device = unsafe { Box::from_raw(ptr) };
        assert_eq!(
            device.device.features(),
            wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF
        );
        assert_eq!(device.device.limits(), wgpu::Limits::default());
        println!("DMA-BUF test GPU: {}", device.device.adapter_info().name);
        // node closes here; the device retains its own fd.
        device
    }

    fn target_handle(
        device: *const NativeDevice,
        size: [u32; 2],
        usage: u32,
        [base, view]: [u32; 2],
    ) -> *mut NativeTexture {
        unsafe { wpe_webgpu_dmabuf_texture_create(device, size[0], size[1], usage, base, view) }
    }

    fn shareable_texture(
        device: &NativeDevice,
        usage: wgpu::TextureUsages,
        base: wgpu::TextureFormat,
    ) -> Box<NativeTexture> {
        let formats = [format(base), ABSENT];
        owned(target_handle(
            device,
            [WIDTH, HEIGHT],
            usage.bits(),
            formats,
        ))
    }

    fn encode_clear(
        device: &NativeDevice,
        view: &NativeTextureView,
        color: [u8; 4],
    ) -> Box<NativeCommandBuffer> {
        let color = color.map(|channel| f64::from(channel) / 255.0);
        let mut encoder = encoder(device);
        let mut pass = begin_pass(&mut encoder, &attachment(view, Some(color)), ptr::null());
        assert!(unsafe { wpe_webgpu_render_pass_end(&mut *pass) });
        finish(&mut encoder)
    }

    fn verify_external_consumer(metadata: &FrameMetadata, fd: &OwnedFd, expected: [u8; 4]) {
        let consumer =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/dmabuf-consumer/consumer");
        assert!(
            consumer.is_file(),
            "build the existing dmabuf-consumer first: make -C prototypes/wpe-webgpu/dmabuf-consumer"
        );
        // Fresh DRM open, not a duplicate of the producer's GBM file description.
        let node = open_node();
        let child_fds = [node.as_raw_fd(), fd.as_raw_fd()];
        let mut command = Command::new(consumer);
        command.args(child_fds.map(|fd| fd.to_string())).args([
            metadata.format.to_string(),
            metadata.width.to_string(),
            metadata.height.to_string(),
            metadata.stride.to_string(),
            metadata.offset.to_string(),
            metadata.modifier.to_string(),
            format!("0x{:08x}", u32::from_be_bytes(expected)),
        ]);
        unsafe {
            command.pre_exec(move || {
                for fd in child_fds {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let status = command.status().expect("launch independent EGL consumer");
        assert!(status.success(), "EGL consumer status: {status}");
    }

    #[test]
    fn adapter_render_node_requires_supported_drm_identity() {
        let mut drm = vk::PhysicalDeviceDrmPropertiesEXT {
            has_primary: vk::TRUE,
            primary_major: i64::from(DRM_MAJOR),
            primary_minor: 1,
            render_major: i64::from(DRM_MAJOR),
            render_minor: 129,
            ..Default::default()
        };
        assert_eq!(supported_render_node(&drm), None);
        drm.has_render = vk::TRUE;
        assert_eq!(supported_render_node(&drm), Some((DRM_MAJOR, 129)));
        for minor in [-1, 127, 192, i64::from(u32::MAX) + 129] {
            drm.render_minor = minor;
            assert_eq!(supported_render_node(&drm), None);
        }
        drm.render_minor = 191;
        assert_eq!(supported_render_node(&drm), Some((DRM_MAJOR, 191)));
        for major in [-1, 225, i64::from(u32::MAX) + 227] {
            drm.render_major = major;
            assert_eq!(supported_render_node(&drm), None);
        }
    }

    #[test]
    fn adapter_selected_device_renders_and_exports() {
        let adapter = adapter();
        let ptr = unsafe { wpe_webgpu_dmabuf_device_create_for_adapter(&*adapter) };
        assert!(
            !ptr.is_null(),
            "adapter-selected presentation device required"
        );
        let device = unsafe { Box::from_raw(ptr) };
        assert!(unsafe { wpe_webgpu_dmabuf_device_is_live(&*device) });
        let node = &device.gbm.as_ref().unwrap()._node;
        let (_, identity) = duplicate_render_node(node.as_raw_fd()).unwrap();
        let hal = unsafe { adapter.adapter.as_hal::<Vulkan>() }.unwrap();
        assert_eq!(query_render_node(&hal), Some(identity));
        drop(hal);
        let flags = unsafe { libc::fcntl(node.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
        println!(
            "GPU: {}, DRM node: {identity:?}",
            device.device.adapter_info().name
        );
        drop(adapter);

        let mut texture = shareable_texture(&device, RENDER_AND_COPY, RGBA8_UNORM);
        let color_view = view(&texture);
        assert!(submit(
            &device,
            &mut encode_draw(&device, &color_view, RGBA8_UNORM)
        ));
        let pixels = copy_texel(&device, &texture);
        assert_eq!(pixels, RGBA);
        let mut output = EMPTY;
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut output)
        });
        let fd = unsafe { OwnedFd::from_raw_fd(output.fd) };
        assert_eq!((output.format, output.modifier), (ABGR8888, LINEAR));
        assert_eq!((output.width, output.height), (WIDTH, HEIGHT));
        println!("Drawn texel: {pixels:?}, exported {output:?}");
        drop(fd);
    }

    #[test]
    fn adapter_selected_device_rejects_null() {
        assert!(unsafe { wpe_webgpu_dmabuf_device_create_for_adapter(ptr::null()) }.is_null());
        assert!(unsafe { wpe_webgpu_dmabuf_device_create(ptr::null(), -1) }.is_null());
    }

    #[test]
    #[ignore = "requires a software Vulkan adapter (e.g. lavapipe)"]
    fn adapter_selected_device_rejects_software_adapter() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN))
            .into_iter()
            .find(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu)
            .expect("incompatible software Vulkan adapter required");
        let info = adapter.get_info();
        println!("Incompatible GPU: {}", info.name);
        let adapter = NativeAdapter {
            name: std::ffi::CString::new(info.name).unwrap(),
            limits: crate::NativeLimits::from_adapter(&adapter),
            adapter,
            _instance: instance,
        };
        assert!(unsafe { wpe_webgpu_dmabuf_device_create_for_adapter(&adapter) }.is_null());
    }

    #[test]
    fn present_device_limits_report_granted_defaults_and_outlive_adapter() {
        let adapter = adapter();
        let device = present_device(&adapter);
        let flags = adapter.adapter.get_downlevel_capabilities().flags;
        let expected = crate::NativeLimits::from_limits(device.device.limits(), flags);
        let handle = ptr::from_ref(device.as_ref());
        let snapshot = unsafe { crate::wpe_webgpu_device_limits(handle) };
        assert!(!snapshot.is_null());
        assert_eq!(unsafe { &*snapshot }, &expected);
        unsafe { crate::wpe_webgpu_adapter_destroy(Box::into_raw(adapter)) };
        assert_eq!(unsafe { crate::wpe_webgpu_device_limits(handle) }, snapshot);
        assert_eq!(unsafe { &*snapshot }, &expected);
        unsafe { crate::wpe_webgpu_device_destroy(Box::into_raw(device)) };
    }

    #[test]
    fn rejects_invalid_node_device_and_target() {
        let adapter = adapter();
        let file = File::open("/dev/null").unwrap();
        let rgba = [format(RGBA8_UNORM), ABSENT];
        unsafe {
            assert!(wpe_webgpu_dmabuf_device_create(&*adapter, -1).is_null());
            assert!(wpe_webgpu_dmabuf_device_create(&*adapter, file.as_raw_fd()).is_null());
            let ordinary = wpe_webgpu_device_create(&*adapter);
            assert!(!ordinary.is_null());
            let ordinary = Box::from_raw(ordinary);
            assert!(!wpe_webgpu_dmabuf_device_is_live(&*ordinary));
            let (size, usage) = ([WIDTH, HEIGHT], RENDER_ONLY.bits());
            assert!(target_handle(&*ordinary, size, usage, rgba).is_null());
            assert!(target_handle(ptr::null(), size, usage, rgba).is_null());
        }
        let mut device = present_device(&adapter);
        assert!(unsafe { wpe_webgpu_dmabuf_device_is_live(&*device) });
        let too_large = device.device.limits().max_texture_dimension_2d + 1;
        for size in [[0, HEIGHT], [WIDTH, too_large]] {
            assert!(target_handle(&*device, size, RENDER_ONLY.bits(), rgba).is_null());
        }
        let size = [WIDTH, HEIGHT];
        for usage in [
            0,
            wgpu::TextureUsages::COPY_SRC.bits(),
            (RENDER_ONLY | wgpu::TextureUsages::COPY_DST).bits(),
            (RENDER_AND_COPY | wgpu::TextureUsages::TEXTURE_BINDING).bits(),
            RENDER_ONLY.bits() | (1 << 31),
        ] {
            assert!(target_handle(&*device, size, usage, rgba).is_null());
        }
        for base in [0, format(wgpu::TextureFormat::Rgba16Float), u32::MAX] {
            for usage in [RENDER_ONLY, RENDER_AND_COPY] {
                assert!(target_handle(&*device, size, usage.bits(), [base, ABSENT]).is_null());
            }
        }
        unsafe { crate::wpe_webgpu_device_mark_destroyed(&mut *device) };
        assert!(!unsafe { wpe_webgpu_dmabuf_device_is_live(&*device) });
    }

    #[test]
    fn exported_render_target_retains_pixels_and_invalidates_commands() {
        verify_render_target_export(RGBA8_UNORM, ABGR8888);
        verify_render_target_export(BGRA8_UNORM, ARGB8888);
    }

    fn verify_render_target_export(format: wgpu::TextureFormat, fourcc: u32) {
        let adapter = adapter();
        let device = present_device(&adapter);
        let mut texture = shareable_texture(&device, RENDER_ONLY, format);
        assert!(unsafe { wpe_webgpu_dmabuf_texture_is_live(&*device, &*texture) });
        let color_view = view(&texture);
        let mut submitted = encode_clear(&device, &color_view, RGBA);
        let mut pending = encode_clear(&device, &color_view, RGBA);
        let mut output = EMPTY;
        // A recorded but unsubmitted color command does not establish layout.
        assert!(!unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut output)
        });
        assert_eq!(output, EMPTY);
        assert!(submit(&device, &mut submitted));
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut output)
        });
        let fd = unsafe { OwnedFd::from_raw_fd(output.fd) };
        assert!(!unsafe { wpe_webgpu_dmabuf_texture_is_live(&*device, &*texture) });
        println!("exported {output:?}");
        assert_eq!((output.format, output.modifier), (fourcc, LINEAR));
        assert_eq!((output.width, output.height), (WIDTH, HEIGHT));
        assert!(output.stride >= WIDTH * 4);
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
        assert!(unsafe { wpe_webgpu_texture_create_view(&*texture, &DEFAULT_VIEW) }.is_null());
        assert!(!submit(&device, &mut pending));
        let mut again = EMPTY;
        assert!(!unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut again)
        });
        assert_eq!(again, EMPTY);
        // Exported fd has its own lifetime; no producer resource is required.
        drop(pending);
        drop(submitted);
        drop(color_view);
        drop(texture);
        drop(device);
        drop(adapter);
        verify_external_consumer(&output, &fd, RGBA);
    }

    fn encode_draw(
        device: &NativeDevice,
        view: &NativeTextureView,
        format: wgpu::TextureFormat,
    ) -> Box<NativeCommandBuffer> {
        const SHADER: &str = "
            @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                let p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
                return vec4f(p[i], 0.0, 1.0);
            }
            @fragment fn fs() -> @location(0) vec4f {
                return vec4f(33.0, 101.0, 195.0, 135.0) / 255.0;
            }";
        let module = shader(device, SHADER);
        let fragment = stage(&module);
        let targets = [target(format)];
        let descriptor = pipeline_descriptor(&module, &fragment, &targets);
        let pipeline = test_support::pipeline(device, &descriptor);
        let mut encoder = encoder(device);
        let mut pass = begin_pass(&mut encoder, &attachment(view, Some(RED)), ptr::null());
        unsafe {
            assert!(wpe_webgpu_render_set_pipeline(&mut *pass, &*pipeline));
            assert!(wpe_webgpu_render_draw(&mut *pass, 3, 1, 0, 0));
            assert!(wpe_webgpu_render_pass_end(&mut *pass));
        }
        finish(&mut encoder)
    }

    fn copy_texel(device: &NativeDevice, texture: &NativeTexture) -> [u8; 4] {
        read_texels(device, texture, [WIDTH / 2, HEIGHT / 2], [1, 1])[0]
    }

    fn ordinary_texture(device: &NativeDevice) -> Box<NativeTexture> {
        let descriptor = texture_2d(WIDTH, HEIGHT, RGBA8_UNORM, RENDER_AND_COPY);
        test_support::texture(device, &descriptor)
    }

    #[test]
    fn copyable_target_requires_draw_then_exports_the_copied_pixels() {
        verify_copyable_target_export(RGBA8_UNORM, ABGR8888, RGBA);
        verify_copyable_target_export(BGRA8_UNORM, ARGB8888, BGRA);
    }

    fn verify_copyable_target_export(
        format: wgpu::TextureFormat,
        fourcc: u32,
        expected_bytes: [u8; 4],
    ) {
        let device = present_device(&adapter());
        let mut texture = shareable_texture(&device, RENDER_AND_COPY, format);
        assert!(unsafe { wpe_webgpu_dmabuf_texture_is_live(&*device, &*texture) });
        let mut ordinary = ordinary_texture(&device);
        let ordinary_view = view(&ordinary);
        const CONTROL: [u8; 4] = [211, 180, 103, 255];
        assert!(submit(
            &device,
            &mut encode_clear(&device, &ordinary_view, CONTROL)
        ));
        assert_eq!(copy_texel(&device, &texture), [0; 4]);
        let mut output = EMPTY;
        assert!(!unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut output)
        });
        assert_eq!(output, EMPTY);

        let color_view = view(&texture);
        assert!(submit(
            &device,
            &mut encode_draw(&device, &color_view, format)
        ));
        let copied = copy_texel(&device, &texture);
        println!("drawn texel: {copied:?}");
        assert_eq!(copied, expected_bytes);
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *texture, &mut output)
        });
        let fd = unsafe { OwnedFd::from_raw_fd(output.fd) };
        assert_eq!((output.format, output.modifier), (fourcc, LINEAR));
        verify_external_consumer(&output, &fd, RGBA);

        assert_eq!(copy_texel(&device, &ordinary), CONTROL);
        let mut ordinary_out = EMPTY;
        assert!(!unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(
                &*device,
                &mut *ordinary,
                &mut ordinary_out,
            )
        });
        assert_eq!(ordinary_out, EMPTY);
        assert_eq!(copy_texel(&device, &ordinary), CONTROL);
    }

    fn view_as(texture: &NativeTexture, view: wgpu::TextureFormat) -> *mut NativeTextureView {
        let descriptor = NativeTextureViewDescriptor {
            format: format(view),
            ..DEFAULT_VIEW
        };
        unsafe { wpe_webgpu_texture_create_view(texture, &descriptor) }
    }

    #[test]
    fn explicit_srgb_views_render_nonlinear_bytes_and_export_linear_storage() {
        let device = present_device(&adapter());
        verify_srgb_view_export(&device, RGBA8_UNORM, ABGR8888, RGBA, SRGB_RGBA);
        verify_srgb_view_export(&device, BGRA8_UNORM, ARGB8888, BGRA, SRGB_BGRA);
    }

    fn verify_srgb_view_export(
        device: &NativeDevice,
        base: wgpu::TextureFormat,
        fourcc: u32,
        linear_bytes: [u8; 4],
        nonlinear_bytes: [u8; 4],
    ) {
        let srgb = base.add_srgb_suffix();
        let formats = [format(base), format(srgb)];
        let usage = RENDER_AND_COPY.bits();
        let mut texture = owned(target_handle(device, [WIDTH, HEIGHT], usage, formats));
        for linear in [view(&texture), owned(view_as(&texture, base))] {
            assert!(submit(device, &mut encode_draw(device, &linear, base)));
            assert_eq!(copy_texel(device, &texture), linear_bytes);
        }
        assert!(view_as(&texture, wgpu::TextureFormat::Rgba16Float).is_null());
        let alternate = owned(view_as(&texture, srgb));
        assert!(submit(device, &mut encode_draw(device, &alternate, srgb)));
        assert_eq!(copy_texel(device, &texture), nonlinear_bytes);
        let mut output = EMPTY;
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(device, &mut *texture, &mut output)
        });
        let fd = unsafe { OwnedFd::from_raw_fd(output.fd) };
        assert_eq!((output.format, output.modifier), (fourcc, LINEAR));
        assert_eq!((output.width, output.height), (WIDTH, HEIGHT));
        drop(alternate);
        drop(texture);
        verify_external_consumer(&output, &fd, SRGB_RGBA);
    }

    #[test]
    fn rejects_undeclared_and_incompatible_view_formats() {
        let device = present_device(&adapter());
        for (base, unrelated) in [(RGBA8_UNORM, BGRA8_UNORM), (BGRA8_UNORM, RGBA8_UNORM)] {
            let texture = shareable_texture(&device, RENDER_ONLY, base);
            assert!(view_as(&texture, base.add_srgb_suffix()).is_null());
            for invalid in [base, unrelated, unrelated.add_srgb_suffix()] {
                let formats = [format(base), format(invalid)];
                let usage = RENDER_ONLY.bits();
                assert!(target_handle(&*device, [WIDTH, HEIGHT], usage, formats).is_null());
            }
        }
    }

    #[test]
    fn exported_target_rejects_mixed_submission_without_altering_other_frame() {
        const CONTROL: [u8; 4] = [217, 42, 103, 255];
        let adapter = adapter();
        let device = present_device(&adapter);
        let mut target = shareable_texture(&device, RENDER_ONLY, BGRA8_UNORM);
        let target_view = view(&target);
        let mut control = shareable_texture(&device, RENDER_ONLY, RGBA8_UNORM);
        let control_view = view(&control);
        assert!(submit(
            &device,
            &mut encode_clear(&device, &target_view, RGBA)
        ));
        assert!(submit(
            &device,
            &mut encode_clear(&device, &control_view, CONTROL)
        ));
        let mut forbidden = encode_clear(&device, &target_view, CONTROL);
        let mut unrelated = encode_clear(&device, &control_view, RGBA);
        let mut target_out = EMPTY;
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *target, &mut target_out)
        });
        let target_fd = unsafe { OwnedFd::from_raw_fd(target_out.fd) };
        let batch = [&mut *unrelated as *mut _, &mut *forbidden as *mut _];
        assert!(!unsafe { wpe_webgpu_queue_submit(&*device, batch.as_ptr(), batch.len()) });
        let mut control_out = EMPTY;
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(&*device, &mut *control, &mut control_out)
        });
        let control_fd = unsafe { OwnedFd::from_raw_fd(control_out.fd) };
        verify_external_consumer(&target_out, &target_fd, RGBA);
        verify_external_consumer(&control_out, &control_fd, CONTROL);
    }
}
