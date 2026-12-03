use crate::frame::{Frame, RenderNode};
use ash::vk;
use std::ffi::CStr;
use wgpu::hal::{self, api::Vulkan};
use wgpu::*;

fn matches_node(instance: &ash::Instance, physical: vk::PhysicalDevice, node: &RenderNode) -> bool {
    let extensions = unsafe { instance.enumerate_device_extension_properties(physical) }
        .expect("enumerate Vulkan device extensions");
    let supports = |name: &CStr| {
        extensions
            .iter()
            .any(|ext| ext.extension_name_as_c_str().ok() == Some(name))
    };
    if !supports(ash::ext::physical_device_drm::NAME)
        || !supports(ash::ext::queue_family_foreign::NAME)
    {
        return false;
    }
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    drm.has_render == vk::TRUE
        && drm.render_major == i64::from(node.major)
        && drm.render_minor == i64::from(node.minor)
}

fn find_adapter(instance: &Instance, node: &RenderNode) -> Adapter {
    let raw_instance = unsafe { instance.as_hal::<Vulkan>() }
        .expect("Vulkan instance")
        .shared_instance()
        .raw_instance();
    let adapters = pollster::block_on(instance.enumerate_adapters(Backends::VULKAN));
    adapters
        .into_iter()
        .find(|adapter| {
            let hardware = matches!(
                adapter.get_info().device_type,
                DeviceType::IntegratedGpu | DeviceType::DiscreteGpu
            );
            if !hardware
                || !adapter
                    .features()
                    .contains(Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
            {
                return false;
            }
            let hal = unsafe { adapter.as_hal::<Vulkan>() }.expect("Vulkan adapter");
            matches_node(raw_instance, hal.raw_physical_device(), node)
        })
        .expect("no matching hardware Vulkan adapter with dma-buf and foreign ownership support")
}

pub fn create_device(node: &RenderNode) -> (Device, Queue) {
    let instance = Instance::new(InstanceDescriptor {
        backends: Backends::VULKAN,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter = find_adapter(&instance, node);
    println!("Vulkan adapter: {:?}", adapter.get_info());
    let desc = DeviceDescriptor {
        required_features: Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF,
        ..Default::default()
    };
    let hal_device = {
        let hal = unsafe { adapter.as_hal::<Vulkan>() }.expect("Vulkan adapter");
        // The physical device was checked for this extension. Enable it in addition
        // to wgpu's dma-buf import extensions to release ownership to EGL/GL.
        unsafe {
            hal.open_with_callback(
                desc.required_features,
                &desc.required_limits,
                &desc.memory_hints,
                Some(Box::new(|args| {
                    args.extensions.push(ash::ext::queue_family_foreign::NAME)
                })),
            )
        }
        .expect("open Vulkan device with foreign queue extension")
    };
    unsafe { adapter.create_device_from_hal::<Vulkan>(hal_device, &desc) }
        .expect("wrap Vulkan device and queue in wgpu")
}

pub fn import_texture(device: &Device, frame: &Frame) -> Texture {
    let desc = TextureDescriptor {
        label: Some("GBM rgba8"),
        size: crate::SIZE,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: crate::FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    };
    let texture = import_hal_texture(device, frame, &desc);
    // Fresh contents are discarded by the first render pass. HAL guard is gone.
    unsafe { device.create_texture_from_hal::<Vulkan>(texture, &desc, TextureUses::UNINITIALIZED) }
}

fn import_hal_texture(
    device: &Device,
    frame: &Frame,
    desc: &TextureDescriptor<'_>,
) -> hal::vulkan::Texture {
    let hal_desc = hal::TextureDescriptor {
        label: desc.label,
        size: desc.size,
        mip_level_count: desc.mip_level_count,
        sample_count: desc.sample_count,
        dimension: desc.dimension,
        format: desc.format,
        usage: TextureUses::COLOR_TARGET,
        memory_flags: hal::MemoryFlags::empty(),
        view_formats: vec![],
    };
    let hal = unsafe { device.as_hal::<Vulkan>() }.expect("Vulkan device");
    let m = &frame.metadata;
    // GBM allocates a fresh single-plane RGBA8 image matching these descriptors.
    unsafe {
        hal.texture_from_dmabuf_fd(
            frame.duplicate_fd(),
            &hal_desc,
            m.modifier,
            m.stride.into(),
            m.offset.into(),
        )
    }
    .expect("Vulkan dma-buf import")
}

/// One-way, synchronous handoff.
/// Safety: the last completed use must be a color-target write on this device.
/// The caller must exclusively own the queue and never use the texture again.
pub unsafe fn release_to_foreign(device: &Device, texture: &Texture) {
    let hal = unsafe { device.as_hal::<Vulkan>() }.expect("Vulkan device");
    let image = unsafe { texture.as_hal::<Vulkan>() }.expect("Vulkan texture");
    let raw = hal.raw_device();
    let family = hal.queue_family_index();
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
        .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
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
    // The preceding wgpu submission has completed, and this single-threaded
    // harness exclusively uses the Vulkan queue until the release completes.
    unsafe { submit_release(raw, hal.raw_queue(), family, barrier) };
}

unsafe fn submit_release(
    raw: &ash::Device,
    queue: vk::Queue,
    family: u32,
    barrier: vk::ImageMemoryBarrier<'_>,
) {
    unsafe {
        let pool_info = vk::CommandPoolCreateInfo::default().queue_family_index(family);
        let pool = raw
            .create_command_pool(&pool_info, None)
            .expect("release command pool");
        let allocate = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .command_buffer_count(1);
        let commands = raw
            .allocate_command_buffers(&allocate)
            .expect("release command buffer");
        let command = commands[0];
        raw.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())
            .expect("begin release");
        raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        raw.end_command_buffer(command).expect("end release");
        let submit = vk::SubmitInfo::default().command_buffers(&commands);
        raw.queue_submit(queue, &[submit], vk::Fence::null())
            .expect("submit foreign release");
        raw.queue_wait_idle(queue).expect("finish foreign release");
        raw.destroy_command_pool(pool, None);
    }
}
