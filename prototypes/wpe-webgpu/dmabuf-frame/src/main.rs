mod frame;
mod vulkan;

use std::path::PathBuf;
use std::time::Duration;
use wgpu::*;

const WIDTH: u32 = 96;
const HEIGHT: u32 = 64;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const SIZE: Extent3d = Extent3d {
    width: WIDTH,
    height: HEIGHT,
    depth_or_array_layers: 1,
};

fn create_pipeline(device: &Device) -> RenderPipeline {
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("four quadrants"),
        source: ShaderSource::Wgsl(include_str!("quadrants.wgsl").into()),
    });
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("frame pattern"),
        layout: None,
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(FORMAT.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn render(device: &Device, queue: &Queue, texture: &Texture, pipeline: Option<&RenderPipeline>) {
    let view = texture.create_view(&TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    let magenta = Color {
        r: 1.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    };
    let attachment = RenderPassColorAttachment {
        view: &view,
        depth_slice: None,
        resolve_target: None,
        ops: Operations {
            load: LoadOp::Clear(magenta),
            store: StoreOp::Store,
        },
    };
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        color_attachments: &[Some(attachment)],
        ..Default::default()
    });
    if let Some(pipeline) = pipeline {
        pass.set_pipeline(pipeline);
        pass.draw(0..3, 0..1);
    }
    drop(pass);
    let submission = queue.submit([encoder.finish()]);
    device
        .poll(PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(10)),
        })
        .expect("wgpu render submission did not complete");
}

fn render_frame(
    device: &Device,
    queue: &Queue,
    frame: &frame::Frame,
    pipeline: Option<&RenderPipeline>,
) {
    let texture = vulkan::import_texture(device, frame);
    render(device, queue, &texture, pipeline);
    // No more wgpu use of the released texture. Its dma-buf remains owned by GBM.
    unsafe { vulkan::release_to_foreign(device, &texture) };
}

fn assert_pixels(pixels: &[u8], expected: impl Fn(u32, u32) -> [u8; 4]) {
    assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
    for (index, pixel) in pixels.chunks_exact(4).enumerate() {
        let x = index as u32 % WIDTH;
        let y = index as u32 / WIDTH;
        assert_eq!(pixel, expected(x, y), "pixel ({x}, {y})");
    }
}

fn quadrant_pixel(x: u32, y: u32) -> [u8; 4] {
    match (x < WIDTH / 2, y < HEIGHT / 2) {
        (true, true) => [255, 0, 0, 255],
        (false, true) => [0, 255, 0, 255],
        (true, false) => [0, 0, 255, 255],
        (false, false) => [255, 255, 0, 255],
    }
}

enum Mode {
    Standalone,
    Consumer(PathBuf),
    PresentPair(PathBuf),
}

fn parse_mode(mut args: impl Iterator<Item = String>) -> Mode {
    let mode = match args.next() {
        None => Mode::Standalone,
        Some(flag) if flag == "--present-pair" => {
            Mode::PresentPair(args.next().expect("--present-pair requires PROGRAM").into())
        }
        Some(executable) => Mode::Consumer(executable.into()),
    };
    assert!(args.next().is_none(), "unexpected extra argument");
    mode
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect(
        "usage: wpe-webgpu-dmabuf-frame RENDER_NODE [CONSUMER_EXECUTABLE | --present-pair PROGRAM]",
    );
    let mode = parse_mode(args);
    let node = frame::RenderNode::open(&path);
    let (device, queue) = vulkan::create_device(&node);
    let pipeline = create_pipeline(&device);
    // Separate, concurrently live allocations: the control cannot accidentally
    // pass because the allocator reused the patterned frame's storage.
    let control = frame::Frame::allocate(&node);
    let pattern = frame::Frame::allocate(&node);
    render_frame(&device, &queue, &control, None);
    render_frame(&device, &queue, &pattern, Some(&pipeline));
    let magenta = [255, 0, 255, 255];
    match mode {
        Mode::Standalone => {}
        Mode::Consumer(executable) => {
            control.check_external_consumer(&executable, &path, magenta);
            pattern.check_external_consumer(
                &executable,
                &path,
                quadrant_pixel(WIDTH / 2, HEIGHT / 2),
            );
        }
        Mode::PresentPair(executable) => control.present_pair(&pattern, &executable, &path),
    }
    assert_frame_contents(&control, &pattern, magenta);
}

fn assert_frame_contents(control: &frame::Frame, pattern: &frame::Frame, magenta: [u8; 4]) {
    assert_pixels(&control.read_pixels(), |_, _| magenta);
    assert_pixels(&pattern.read_pixels(), quadrant_pixel);
    assert_pixels(&control.read_pixels(), |_, _| magenta);
    println!(
        "PASS: all {} RGBA pixels match in control and patterned frames; control remains unchanged",
        WIDTH * HEIGHT
    );
}
