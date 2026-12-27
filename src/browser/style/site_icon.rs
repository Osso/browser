//! Website icons, scaled to the pixels they cover and visible on their background.
//!
//! GPUI scales an image with its colors and its transparency apart. The color of a transparent
//! pixel, which is black in most icons, then shows as a dark edge on a light background, and a
//! big icon loses pixels.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::*;
use image::imageops::{FilterType, resize};
use image::{Frame, Rgba32FImage, RgbaImage};

use super::visible_icon::make_visible;

/// The bytes of an icon, or the file that has them.
#[derive(Clone, Hash)]
pub enum SiteIcon {
    Image(Arc<Image>),
    File(Arc<Path>),
}

enum ScaledIcon {}

impl Asset for ScaledIcon {
    /// The icon, how many pixels its longest side covers, and its background as `0xRRGGBBAA`.
    type Source = (SiteIcon, u32, u32);
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        (icon, side, background): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let image = match icon {
                SiteIcon::Image(image) => image,
                SiteIcon::File(path) => {
                    let bytes = std::fs::read(path).map_err(|error| Arc::new(error.into()))?;
                    Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
                }
            };
            let decoded = image.to_image_data(renderer)?;
            Ok(draw(&decoded, side, rgba(background)).unwrap_or(decoded))
        }
    }
}

/// `background` is the color behind the icon.
pub fn site_icon(icon: SiteIcon, size: Pixels, background: Rgba) -> Img {
    let load = move |window: &mut Window, cx: &mut App| {
        let side = (f32::from(size) * window.scale_factor()).round().max(1.) as u32;
        window.use_asset::<ScaledIcon>(&(icon.clone(), side, background.into()), cx)
    };
    img(load).size(size).flex_none()
}

fn draw(image: &RenderImage, side: u32, background: Rgba) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let pixels = RgbaImage::from_raw(width, height, image.as_bytes(0)?.to_vec())?;
    let longest = width.max(height).max(1);
    let scaled = |length: u32| (length * side).div_ceil(longest).max(1);
    let mut pixels = resize_blended(&pixels, scaled(width), scaled(height));
    make_visible(&mut pixels, background);
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

/// The order of the color channels does not matter.
fn resize_blended(pixels: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let mut blended = Rgba32FImage::from_fn(pixels.width(), pixels.height(), |x, y| {
        let [a, b, c, alpha] = pixels
            .get_pixel(x, y)
            .0
            .map(|value| f32::from(value) / 255.);
        image::Rgba([a * alpha, b * alpha, c * alpha, alpha])
    });
    blended = resize(&blended, width, height, FilterType::Triangle);
    RgbaImage::from_fn(width, height, |x, y| {
        let [a, b, c, weight] = match blended.get_pixel(x, y).0 {
            // GPUI can still mix this pixel with the visible ones beside it.
            [.., alpha] if alpha < 0.5 / 255. => sum_around(&blended, x, y),
            visible => visible,
        };
        let byte = |value: f32| (value * 255.).round() as u8;
        let channel = |sum: f32| byte(sum / weight.max(f32::MIN_POSITIVE));
        let alpha = byte(blended.get_pixel(x, y).0[3]);
        image::Rgba([channel(a), channel(b), channel(c), alpha])
    })
}

fn sum_around(blended: &Rgba32FImage, x: u32, y: u32) -> [f32; 4] {
    let mut sum = [0.; 4];
    for near_y in y.saturating_sub(1)..=(y + 1).min(blended.height() - 1) {
        for near_x in x.saturating_sub(1)..=(x + 1).min(blended.width() - 1) {
            let near = blended.get_pixel(near_x, near_y).0;
            sum.iter_mut()
                .zip(near)
                .for_each(|(sum, near)| *sum += near);
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use image::RgbaImage;

    use super::resize_blended;

    const YELLOW: [u8; 3] = [0xec, 0xb2, 0x2e];

    /// A yellow disc. What is around it is transparent and black, as in the icons of websites.
    fn disc(side: u32) -> RgbaImage {
        let middle = side as f32 / 2.;
        RgbaImage::from_fn(side, side, |x, y| {
            let distance = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
            if distance < middle * 0.8 {
                image::Rgba([YELLOW[0], YELLOW[1], YELLOW[2], 255])
            } else {
                image::Rgba([0; 4])
            }
        })
    }

    #[test]
    fn a_scaled_icon_keeps_its_color_at_the_edge() {
        for (from, to) in [(32, 25), (256, 16), (16, 33)] {
            let scaled = resize_blended(&disc(from), to, to);
            let mut edges = 0;
            for (x, y, pixel) in scaled.enumerate_pixels() {
                let [red, green, blue, alpha] = pixel.0;
                edges += u32::from((1..255).contains(&alpha));
                let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
                let is_yellow =
                    near(red, YELLOW[0]) && near(green, YELLOW[1]) && near(blue, YELLOW[2]);
                let is_beside_disc = sum_around_alpha(&scaled, x, y) > 0;
                assert!(
                    is_yellow || !is_beside_disc,
                    "{from} to {to}: {x},{y} {pixel:?}"
                );
            }
            assert!(edges > 8, "{from} to {to} has no soft edge");
            assert_eq!(scaled.get_pixel(0, 0).0[3], 0);
        }
    }

    fn sum_around_alpha(pixels: &RgbaImage, x: u32, y: u32) -> u32 {
        pixels
            .enumerate_pixels()
            .filter(|(near_x, near_y, _)| near_x.abs_diff(x) <= 1 && near_y.abs_diff(y) <= 1)
            .map(|(_, _, pixel)| u32::from(pixel.0[3]))
            .sum()
    }
}
