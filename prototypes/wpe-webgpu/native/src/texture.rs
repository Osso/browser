use super::dmabuf::{
    Frame, FrameMetadata, PresentState, ReleaseFailure, release_to_foreign, transition_for_export,
};
use super::enums::{
    TEXTURE_ASPECTS, TEXTURE_DIMENSIONS, TEXTURE_FORMATS, VIEW_DIMENSIONS, decode, decode_optional,
    optional_count,
};
use super::guard::{create, ffi, ffi_handle, reject, release, scoped, span};
use super::{DeviceIdentity, NativeDevice};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// The usages of the WebGPU standard. wgpu has more.
const WEB_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::COPY_SRC
    .union(wgpu::TextureUsages::COPY_DST)
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::STORAGE_BINDING)
    .union(wgpu::TextureUsages::RENDER_ATTACHMENT);

fn texture_usage(bits: u32) -> Option<wgpu::TextureUsages> {
    match wgpu::TextureUsages::from_bits(bits).filter(|usage| WEB_USAGES.contains(*usage)) {
        Some(usage) => Some(usage),
        None => reject("The texture usage is not supported."),
    }
}

/// Layout matches wpe_webgpu_texture_descriptor in the C header.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeTextureDescriptor {
    pub(crate) size: Extent,
    pub(crate) mip_level_count: u32,
    pub(crate) sample_count: u32,
    pub(crate) dimension: u32,
    pub(crate) format: u32,
    pub(crate) usage: u32,
    pub(crate) view_formats: *const u32,
    pub(crate) view_format_count: usize,
}

/// Layout matches wpe_webgpu_texture_view_descriptor in the C header.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeTextureViewDescriptor {
    pub(crate) format: u32,
    pub(crate) dimension: u32,
    pub(crate) usage: u32,
    pub(crate) aspect: u32,
    pub(crate) base_mip_level: u32,
    pub(crate) mip_level_count: u32,
    pub(crate) base_array_layer: u32,
    pub(crate) array_layer_count: u32,
}

impl NativeTextureViewDescriptor {
    fn resolve(&self) -> Option<wgpu::TextureViewDescriptor<'static>> {
        let usage = match self.usage {
            0 => None,
            bits => Some(texture_usage(bits)?),
        };
        Some(wgpu::TextureViewDescriptor {
            label: None,
            format: decode_optional(TEXTURE_FORMATS, self.format)?,
            dimension: decode_optional(VIEW_DIMENSIONS, self.dimension)?,
            usage,
            aspect: decode(TEXTURE_ASPECTS, self.aspect)?,
            base_mip_level: self.base_mip_level,
            mip_level_count: optional_count(self.mip_level_count),
            base_array_layer: self.base_array_layer,
            array_layer_count: optional_count(self.array_layer_count),
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Extent {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth_or_array_layers: u32,
}

impl Extent {
    pub(crate) fn native(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: self.depth_or_array_layers,
        }
    }
}

/// Matches wpe_webgpu_buffer_layout. The counts can be absent.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BufferLayout {
    pub(crate) offset: u64,
    pub(crate) bytes_per_row: u32,
    pub(crate) rows_per_image: u32,
}

impl BufferLayout {
    pub(crate) fn native(&self) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout {
            offset: self.offset,
            bytes_per_row: optional_count(self.bytes_per_row),
            rows_per_image: optional_count(self.rows_per_image),
        }
    }
}

/// Matches wpe_webgpu_texture_copy.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextureCopy {
    pub(crate) texture: *const NativeTexture,
    pub(crate) mip_level: u32,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) z: u32,
    pub(crate) aspect: u32,
}

impl TextureCopy {
    pub(crate) unsafe fn texture<'a>(&self) -> Option<&'a NativeTexture> {
        unsafe { self.texture.as_ref() }
    }

    pub(crate) unsafe fn resolve<'a>(
        &self,
        identity: &DeviceIdentity,
    ) -> Option<wgpu::TexelCopyTextureInfo<'a>> {
        Some(wgpu::TexelCopyTextureInfo {
            texture: unsafe { self.texture() }?.for_device(identity)?,
            mip_level: self.mip_level,
            origin: wgpu::Origin3d {
                x: self.x,
                y: self.y,
                z: self.z,
            },
            aspect: decode(TEXTURE_ASPECTS, self.aspect)?,
        })
    }
}

/// Owning texture handle. Release and logical destruction are distinct.
pub struct NativeTexture {
    texture: wgpu::Texture,
    device: wgpu::Device,
    identity: DeviceIdentity,
    destroyed: Arc<AtomicBool>,
    present: Option<(Frame, Arc<PresentState>)>,
}

/// The view retains its texture. wgpu rejects its use after the texture is destroyed.
pub struct NativeTextureView {
    view: wgpu::TextureView,
    identity: DeviceIdentity,
    present: Option<Arc<PresentState>>,
}

impl NativeTextureView {
    pub(crate) fn present_state(&self) -> Option<&Arc<PresentState>> {
        self.present.as_ref()
    }

    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::TextureView> {
        self.identity.owned(identity, &self.view)
    }
}

impl NativeTexture {
    unsafe fn create(device: &NativeDevice, descriptor: &NativeTextureDescriptor) -> Option<Self> {
        let view_formats = unsafe { span(descriptor.view_formats, descriptor.view_format_count) }?
            .iter()
            .map(|format| decode(TEXTURE_FORMATS, *format))
            .collect::<Option<Vec<_>>>()?;
        let descriptor = wgpu::TextureDescriptor {
            label: None,
            size: descriptor.size.native(),
            mip_level_count: descriptor.mip_level_count,
            sample_count: descriptor.sample_count,
            dimension: decode(TEXTURE_DIMENSIONS, descriptor.dimension)?,
            format: decode(TEXTURE_FORMATS, descriptor.format)?,
            usage: texture_usage(descriptor.usage)?,
            view_formats: &view_formats,
        };
        let texture = create(device, || device.device.create_texture(&descriptor))?;
        Some(Self::from_texture(device, texture, None))
    }

    pub(crate) fn from_texture(
        device: &NativeDevice,
        texture: wgpu::Texture,
        frame: Option<Frame>,
    ) -> Self {
        let destroyed = Arc::new(AtomicBool::new(false));
        let present = frame.map(|frame| {
            let state = Arc::new(PresentState::new(Arc::clone(&destroyed)));
            (frame, state)
        });
        Self {
            texture,
            device: device.device.clone(),
            identity: device.identity.clone(),
            destroyed,
            present,
        }
    }

    pub(crate) fn export_after_render(&mut self, device: &NativeDevice) -> Option<FrameMetadata> {
        if !self.identity.same_live_device(&device.identity) {
            return None;
        }
        if !self.present_state()?.can_export() {
            return None;
        }
        // Irreversible once begun, even if the release or wait fails.
        self.destroyed.store(true, Ordering::Relaxed);
        let (frame, _) = self.present.take()?;
        let released = self.finish_export(device);
        released.then(|| frame.into_metadata())
    }

    fn finish_export(&self, device: &NativeDevice) -> bool {
        if ffi(None, || Some(transition_for_export(device, &self.texture))).is_none() {
            self.texture.destroy();
            return false;
        }
        let result = ffi(Err(ReleaseFailure::CompletionUnknown), || {
            Some(release_to_foreign(&device.device, &self.texture))
        });
        if matches!(result, Err(ReleaseFailure::CompletionUnknown)) {
            // Fail closed. Raw Vulkan work might still reference the image;
            // keep it alive rather than free it in flight.
            device.identity.mark_destroyed();
            std::mem::forget(self.texture.clone());
            return false;
        }
        self.texture.destroy();
        result.is_ok()
    }

    pub(crate) fn present_state(&self) -> Option<&Arc<PresentState>> {
        self.present.as_ref().map(|(_, state)| state)
    }

    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::Texture> {
        self.identity.owned(identity, &self.texture)
    }

    fn create_view(&self, descriptor: &NativeTextureViewDescriptor) -> Option<NativeTextureView> {
        if !self.identity.is_live() {
            return None;
        }
        let descriptor = descriptor.resolve()?;
        let view = scoped(&self.device, || self.texture.create_view(&descriptor))?;
        Some(NativeTextureView {
            view,
            identity: self.identity.clone(),
            present: self.present_state().cloned(),
        })
    }

    fn destroy(&mut self) {
        if !self.destroyed.swap(true, Ordering::Relaxed) && self.identity.is_live() {
            self.texture.destroy();
        }
        self.present = None;
    }
}

/// # Safety
/// Non-null pointers must refer to live objects and valid spans for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_create(
    device: *const NativeDevice,
    descriptor: *const NativeTextureDescriptor,
) -> *mut NativeTexture {
    ffi_handle(|| unsafe { NativeTexture::create(device.as_ref()?, descriptor.as_ref()?) })
}

/// # Safety
/// Non-null pointers must be live for this call and not concurrently modified.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_create_view(
    texture: *const NativeTexture,
    descriptor: *const NativeTextureViewDescriptor,
) -> *mut NativeTextureView {
    ffi_handle(|| {
        let texture = unsafe { texture.as_ref() }?;
        texture.create_view(unsafe { descriptor.as_ref() }?)
    })
}

/// # Safety
/// A non-null texture must be live and not concurrently used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_destroy(texture: *mut NativeTexture) {
    ffi((), || {
        unsafe { texture.as_mut() }?.destroy();
        Some(())
    });
}

/// # Safety
/// A non-null texture must be a live owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_release(texture: *mut NativeTexture) {
    unsafe { release(texture) };
}

/// # Safety
/// A non-null view must be a live owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_view_release(view: *mut NativeTextureView) {
    unsafe { release(view) };
}
