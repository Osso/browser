//! Phase 0 proof: load a page with WPE WebKit on the headless platform and
//! dump the first rendered frame after load to /tmp/wpe_headless.ppm.

use std::cell::Cell;
use std::rc::Rc;

use glib::prelude::*;
use glib::translate::from_glib_full;
use wpe_platform::{BufferExt, DisplayExt, ViewExt};
use wpe_webkit::WebViewExt;

unsafe extern "C" {
    fn wpe_display_headless_new() -> *mut wpe_platform::ffi::WPEDisplay;
}

fn main() {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://example.com".into());
    let main_loop = glib::MainLoop::new(None, false);

    let display: wpe_platform::Display = unsafe { from_glib_full(wpe_display_headless_new()) };
    DisplayExt::connect(&display).expect("headless display connects");

    let web_view = wpe_webkit::WebView::builder().display(&display).build();
    let view = web_view.wpe_view().expect("web view has a WPE view");
    view.resized(1200, 800);

    let loaded = Rc::new(Cell::new(false));
    let loaded_flag = loaded.clone();
    web_view.connect_load_changed(move |web_view, event| {
        println!("load-changed {event:?} {:?}", web_view.uri());
        if event == wpe_webkit::LoadEvent::Finished {
            loaded_flag.set(true);
        }
    });

    let done = main_loop.clone();
    view.connect_buffer_rendered(move |_, buffer| {
        if !loaded.get() {
            return;
        }
        let kind = buffer.type_().name();
        match buffer.import_to_pixels() {
            Ok(pixels) => {
                let (w, h) = (buffer.width(), buffer.height());
                println!("frame {kind} {w}x{h} bytes={}", pixels.len());
                let alphas: std::collections::BTreeSet<u8> =
                    pixels.as_chunks::<4>().0.iter().map(|px| px[3]).collect();
                println!("first pixel {:?}, alpha values {alphas:?}", &pixels[..4]);
                if let Some(dmabuf) = buffer.downcast_ref::<wpe_platform::BufferDMABuf>() {
                    println!("dmabuf fourcc {:#x}", dmabuf.format());
                }
                write_ppm(&pixels, w as usize, h as usize);
                done.quit();
            }
            Err(error) => println!("frame {kind} import failed: {error}"),
        }
    });

    web_view.load_uri(&url);
    main_loop.run();
}

/// Pixels are premultiplied ARGB8888 in native byte order: B, G, R, A in memory.
fn write_ppm(pixels: &[u8], width: usize, height: usize) {
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    for px in pixels.as_chunks::<4>().0.iter().take(width * height) {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write("/tmp/wpe_headless.ppm", out).expect("write ppm");
}
