//! Pixel rendering for shared-view screenshots: one element crop, or the
//! full viewport with visible boxes outlined and labelled on a copy.
//! This module only reads the snapshot bitmap; it never touches the DOM.

use serde::Deserialize;

use crate::engine::{encode_rgba_png, sample_snapshot, validate_favicon_layout};

/// CSS viewport size and the boxes inside it, as reported by the page.
#[derive(Debug, Deserialize)]
pub(super) struct Layout {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) boxes: Vec<Box>,
}

/// One element rectangle in CSS pixels, with its current snapshot reference.
#[derive(Debug, Deserialize)]
pub(super) struct Box {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) r#ref: String,
}

const OUTLINE: [u8; 4] = [255, 0, 0, 255];
const LABEL_BACKGROUND: [u8; 4] = [255, 255, 255, 255];
const LABEL_FOREGROUND: [u8; 4] = [0, 0, 0, 255];
const GLYPH: u32 = 8;
const GLYPH_ADVANCE: u32 = 9;
const LABEL_PAD: u32 = 2;
// Direct dependency because the label must be readable without a font
// stack: font8x8 is a public-domain 8x8 bitmap font with no transitive
// dependencies, which keeps this rendering self-contained and testable.
use font8x8::legacy::BASIC_LEGACY;

/// Render a viewport PNG: the single fully visible box cropped, or every
/// visible box outlined with its full `@ref` when `annotated` is set.
pub(super) fn render(
    image: &wpe_webkit::Image,
    layout: Layout,
    annotated: bool,
) -> Result<Vec<u8>, String> {
    let (favicon, source) = validate_favicon_layout(image)?;
    let (width, height) = (favicon.width, favicon.height);
    if width == 0 || height == 0 {
        return Err("snapshot has no pixels".into());
    }
    let mut rgba = sample_snapshot(&favicon, &source, (width, width, height));
    let rects = visible_rects(&layout, (width, height))?;
    if annotated {
        for (rect, bx) in &rects {
            draw_outline(&mut rgba, (width, height), *rect);
            draw_label(&mut rgba, (width, height), *rect, &bx.r#ref);
        }
        encode_rgba_png(width, height, &rgba)
    } else {
        let [(rect, _)] = rects.as_slice() else {
            return Err(if rects.is_empty() {
                "box is not visible".into()
            } else {
                "expected exactly one visible box".into()
            });
        };
        let mut cropped = Vec::with_capacity((rect.2 * rect.3 * 4) as usize);
        for row in 0..rect.3 {
            let start = ((rect.1 + row) * width + rect.0) as usize * 4;
            cropped.extend_from_slice(&rgba[start..start + (rect.2 * 4) as usize]);
        }
        encode_rgba_png(rect.2, rect.3, &cropped)
    }
}

type Rect = (u32, u32, u32, u32);

fn visible_rects(layout: &Layout, size: (u32, u32)) -> Result<Vec<(Rect, &Box)>, String> {
    if !layout.width.is_finite()
        || !layout.height.is_finite()
        || layout.width <= 0.0
        || layout.height <= 0.0
        || layout.width * layout.height > 64_000_000.0
        || layout.boxes.len() > 10_000
    {
        return Err("layout viewport is invalid".into());
    }
    let mut rects = Vec::new();
    for bx in &layout.boxes {
        if bx.r#ref.is_empty() || bx.r#ref.len() > 64 {
            return Err("box reference is invalid".into());
        }
        if ![bx.x, bx.y, bx.width, bx.height]
            .iter()
            .all(|value| value.is_finite())
            || bx.width < 0.0
            || bx.height < 0.0
        {
            return Err("box rectangle is invalid".into());
        }
        if bx.width > 0.0
            && bx.height > 0.0
            && bx.x >= 0.0
            && bx.y >= 0.0
            && bx.x + bx.width <= layout.width
            && bx.y + bx.height <= layout.height
        {
            rects.push((pixel_rect(bx, layout, size)?, bx));
        }
    }
    Ok(rects)
}

fn pixel_rect(bx: &Box, layout: &Layout, size: (u32, u32)) -> Result<Rect, String> {
    let scale_x = f64::from(size.0) / layout.width;
    let scale_y = f64::from(size.1) / layout.height;
    let scaled = |value: f64, ceil: bool| -> Result<i64, String> {
        let shifted = if ceil { value - 1e-9 } else { value + 1e-9 };
        if !shifted.is_finite() || shifted < -9.0e18 || shifted > 9.0e18 {
            return Err("box rectangle is invalid".into());
        }
        Ok(if ceil {
            shifted.ceil()
        } else {
            shifted.floor()
        } as i64)
    };
    let x0 = scaled(bx.x * scale_x, false)?.clamp(0, i64::from(size.0));
    let y0 = scaled(bx.y * scale_y, false)?.clamp(0, i64::from(size.1));
    let x1 = scaled((bx.x + bx.width) * scale_x, true)?.clamp(0, i64::from(size.0));
    let y1 = scaled((bx.y + bx.height) * scale_y, true)?.clamp(0, i64::from(size.1));
    if x1 <= x0 || y1 <= y0 {
        return Err("box has no pixels".into());
    }
    Ok((
        u32::try_from(x0).map_err(|_| "box has no pixels".to_owned())?,
        u32::try_from(y0).map_err(|_| "box has no pixels".to_owned())?,
        u32::try_from(x1 - x0).map_err(|_| "box has no pixels".to_owned())?,
        u32::try_from(y1 - y0).map_err(|_| "box has no pixels".to_owned())?,
    ))
}

fn put_pixel(rgba: &mut [u8], size: (u32, u32), x: u32, y: u32, color: [u8; 4]) {
    if x < size.0 && y < size.1 {
        let index = ((y * size.0 + x) * 4) as usize;
        rgba[index..index + 4].copy_from_slice(&color);
    }
}

fn draw_outline(rgba: &mut [u8], size: (u32, u32), rect: Rect) {
    let (x0, y0, w, h) = rect;
    let x1 = x0 + w - 1;
    let y1 = y0 + h - 1;
    for x in x0..=x1 {
        put_pixel(rgba, size, x, y0, OUTLINE);
        put_pixel(rgba, size, x, y1, OUTLINE);
    }
    for y in y0..=y1 {
        put_pixel(rgba, size, x0, y, OUTLINE);
        put_pixel(rgba, size, x1, y, OUTLINE);
    }
}

fn draw_label(rgba: &mut [u8], size: (u32, u32), rect: Rect, text: &str) {
    let (label_width, label_height) =
        (text.len() as u32 * GLYPH_ADVANCE + 3, GLYPH + 2 * LABEL_PAD);
    let mut label_x = rect.0;
    if label_x.saturating_add(label_width) > size.0 {
        label_x = size.0.saturating_sub(label_width);
    }
    let mut label_y = rect.1.saturating_sub(label_height);
    if rect.1 < label_height {
        label_y = rect.1.saturating_add(1);
    }
    if label_y.saturating_add(label_height) > size.1 {
        label_y = size.1.saturating_sub(label_height);
    }
    for y in label_y..label_y.saturating_add(label_height).min(size.1) {
        for x in label_x..label_x.saturating_add(label_width).min(size.0) {
            put_pixel(rgba, size, x, y, LABEL_BACKGROUND);
        }
    }
    for (index, ch) in text.chars().enumerate() {
        if !ch.is_ascii() || ch == '\0' {
            continue;
        }
        let glyph = BASIC_LEGACY[ch as usize];
        let glyph_x = label_x + LABEL_PAD + index as u32 * GLYPH_ADVANCE;
        let glyph_y = label_y + LABEL_PAD;
        for (row, byte) in glyph.iter().enumerate() {
            for bit in 0..GLYPH {
                if byte & (0x80 >> bit) != 0 {
                    put_pixel(
                        rgba,
                        size,
                        glyph_x + bit,
                        glyph_y + row as u32,
                        LABEL_FOREGROUND,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Box, Layout, Rect, pixel_rect, visible_rects};
    use crate::engine::FaviconLayout;

    fn test_layout() -> Layout {
        Layout {
            width: 100.0,
            height: 80.0,
            boxes: vec![
                Box {
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 40.0,
                    r#ref: "@r1".into(),
                },
                Box {
                    x: 60.0,
                    y: 10.0,
                    width: 20.0,
                    height: 20.0,
                    r#ref: "@r2".into(),
                },
                Box {
                    x: -5.0,
                    y: 0.0,
                    width: 20.0,
                    height: 20.0,
                    r#ref: "@off".into(),
                },
            ],
        }
    }

    fn sample_rgba() -> Vec<u8> {
        // 200x160 BGRA source with 8 padding bytes per row; decoded RGBA
        // pixel (x,y) is [x, y, 100+x+y, 255], unique per position mod 256.
        let layout = FaviconLayout {
            width: 200,
            height: 160,
            stride: 808,
            row_bytes: 800,
        };
        let mut source = Vec::with_capacity(808 * 160);
        for y in 0..160_u16 {
            for x in 0..200_u16 {
                source.extend_from_slice(&[
                    ((100 + x + y) % 256) as u8,
                    (y % 256) as u8,
                    (x % 256) as u8,
                    255,
                ]);
            }
            source.extend_from_slice(&[99; 8]);
        }
        crate::engine::sample_snapshot(&layout, &source, (200, 200, 160))
    }

    fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * width + x) * 4) as usize;
        rgba[index..index + 4].try_into().unwrap()
    }

    fn crop_rows(rgba: &[u8], width: u32, rect: Rect) -> Vec<u8> {
        let mut cropped = Vec::new();
        for row in 0..rect.3 {
            let start = ((rect.1 + row) * width + rect.0) as usize * 4;
            cropped.extend_from_slice(&rgba[start..start + (rect.2 * 4) as usize]);
        }
        cropped
    }

    #[test]
    fn visible_boxes_are_exactly_the_fully_inside_ones() {
        let layout = test_layout();
        let refs: Vec<&str> = visible_rects(&layout, (200, 160))
            .unwrap()
            .iter()
            .map(|(_, bx)| bx.r#ref.as_str())
            .collect();
        assert_eq!(refs, ["@r1", "@r2"]);
    }

    #[test]
    fn crop_rect_maps_css_to_exact_device_pixels() {
        let layout = test_layout();
        let rect = pixel_rect(&layout.boxes[0], &layout, (200, 160)).unwrap();
        assert_eq!(rect, (20, 40, 60, 80));
        assert_eq!(
            pixel_rect(&layout.boxes[1], &layout, (200, 160)).unwrap(),
            (120, 20, 40, 40)
        );
    }

    #[test]
    fn row_sliced_crop_returns_exact_source_pixels() {
        let layout = Layout {
            width: 100.0,
            height: 80.0,
            boxes: vec![test_layout().boxes.into_iter().next().unwrap()],
        };
        let rgba = sample_rgba();
        let rects = visible_rects(&layout, (200, 160)).unwrap();
        let [(rect, _)] = rects.as_slice() else {
            panic!("one visible box")
        };
        let cropped = crop_rows(&rgba, 200, *rect);
        assert_eq!(cropped.len(), 60 * 80 * 4);
        assert_eq!(pixel(&cropped, 60, 0, 0), [20, 40, 160, 255]); // source (20,40)
        assert_eq!(pixel(&cropped, 60, 59, 79), [79, 119, 42, 255]); // source (79,119)
        assert_eq!(pixel(&cropped, 60, 30, 40), [50, 80, 230, 255]); // source (50,80)
    }

    #[test]
    fn annotated_outlines_visible_boxes_and_labels_each_ref() {
        let layout = test_layout();
        let mut rgba = sample_rgba();
        for (rect, bx) in visible_rects(&layout, (200, 160)).unwrap() {
            super::draw_outline(&mut rgba, (200, 160), rect);
            super::draw_label(&mut rgba, (200, 160), rect, &bx.r#ref);
        }
        // Box 1 corners: CSS (10,20)-(40,60) -> device (20,40)-(80,120).
        for (x, y) in [(20, 40), (80, 40), (20, 120), (80, 120)] {
            assert_eq!(pixel(&rgba, 200, x, y), [255, 0, 0, 255], "corner {x},{y}");
        }
        assert_eq!(pixel(&rgba, 200, 50, 80), [50, 80, 230, 255]); // untouched interior
        assert_eq!(pixel(&rgba, 200, 120, 20), [255, 0, 0, 255]); // box 2 corner
        assert_eq!(pixel(&rgba, 200, 160, 60), [255, 0, 0, 255]); // box 2 corner
        // "@r1" label above box 1 at y 28..40: '@' row 0 bits 2..=6 set.
        assert_eq!(pixel(&rgba, 200, 20, 28), [255, 255, 255, 255]);
        assert_eq!(pixel(&rgba, 200, 24, 30), [0, 0, 0, 255]); // '@' row 0 bit 2
        assert_eq!(pixel(&rgba, 200, 28, 30), [0, 0, 0, 255]); // '@' row 0 bit 6
        assert_eq!(pixel(&rgba, 200, 23, 30), [255, 255, 255, 255]); // '@' row 0 bit 1 clear
        assert_eq!(pixel(&rgba, 200, 33, 32), [0, 0, 0, 255]); // 'r' row 2 bit 2 (glyph x=31)
        assert_eq!(pixel(&rgba, 200, 45, 30), [0, 0, 0, 255]); // '1' row 0 bit 5 (glyph x=40)
        assert_eq!(pixel(&rgba, 200, 0, 0), [0, 0, 100, 255]); // off-viewport box: no label
    }

    #[test]
    fn layout_deserializes_from_the_page_json_shape() {
        let layout: Layout = serde_json::from_str(
            r#"{"width":100,"height":80,"boxes":[{"x":10,"y":20,"width":30,"height":40,"ref":"@dabc.1"}]}"#,
        )
        .unwrap();
        assert_eq!((layout.width, layout.height), (100.0, 80.0));
        assert_eq!(layout.boxes[0].r#ref, "@dabc.1");
    }

    #[test]
    fn invalid_layouts_and_refs_are_rejected() {
        let bad = |layout: &Layout| visible_rects(layout, (200, 160)).unwrap_err();
        let base = || Box {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            r#ref: "@r".into(),
        };
        assert_eq!(
            bad(&Layout {
                width: 0.0,
                height: 80.0,
                boxes: vec![]
            }),
            "layout viewport is invalid"
        );
        assert_eq!(
            bad(&Layout {
                width: f64::NAN,
                height: 80.0,
                boxes: vec![]
            }),
            "layout viewport is invalid"
        );
        let wrap = |bx: Box| Layout {
            width: 100.0,
            height: 80.0,
            boxes: vec![bx],
        };
        let mut negative = base();
        negative.width = -1.0;
        assert_eq!(bad(&wrap(negative)), "box rectangle is invalid");
        let mut infinite = base();
        infinite.x = f64::INFINITY;
        assert_eq!(bad(&wrap(infinite)), "box rectangle is invalid");
        let mut empty_ref = base();
        empty_ref.r#ref = String::new();
        assert_eq!(bad(&wrap(empty_ref)), "box reference is invalid");
        let mut long_ref = base();
        long_ref.r#ref = "x".repeat(65);
        assert_eq!(bad(&wrap(long_ref)), "box reference is invalid");
    }
}
