//! Gives a website icon that its background hides a lightness that shows on it.

use gpui_kit::{Rgba, rgba};
use image::RgbaImage;

/// The contrast ratio from which a pixel is easy to see.
const CLEAR_CONTRAST: f32 = 2.;
/// The OKLab chroma from which a color is easy to see on gray, also without contrast. Yellow on
/// white has 0.15, and navy on the dark tab bar has 0.08.
const VIVID_CHROMA: f32 = 0.1;
/// An icon with this part of its area easy to see stays as it is. A thin glyph on a black tile
/// covers about 0.07, and an icon that needs help has 0.
const CLEAR_SHARE: f32 = 0.04;
/// The contrast ratio of a changed icon. It is high because the selected row has a lighter
/// background than the rest of the tab bar.
const NEW_CONTRAST: f32 = 7.;

/// A color in OKLab, where equal steps of `lightness` look equal and the hue stays.
#[derive(Clone, Copy)]
struct Lab {
    lightness: f32,
    a: f32,
    b: f32,
}

/// Moves the lightness of all pixels if almost none of them shows on the background. The
/// channels are in the order of GPUI: blue, green, red, alpha.
pub fn make_visible(pixels: &mut RgbaImage, background: Rgba) {
    let ground = luminance(linear(background));
    let area: f32 = pixels.pixels().map(opacity).sum();
    let clear: f32 = pixels
        .pixels()
        .filter(|pixel| is_clear(linear(color_of(pixel)), ground))
        .map(opacity)
        .sum();
    if area == 0. || clear / area >= CLEAR_SHARE {
        return;
    }
    let change = LightnessChange::for_icon(pixels, ground, area);
    for pixel in pixels.pixels_mut() {
        let lab = Lab::from_linear(linear(color_of(pixel)));
        let moved = Lab {
            lightness: change.apply(lab.lightness),
            ..lab
        };
        let [red, green, blue] = moved.to_bytes();
        pixel.0 = [blue, green, red, pixel.0[3]];
    }
}

fn is_clear(color: [f32; 3], ground: f32) -> bool {
    let Lab { a, b, .. } = Lab::from_linear(color);
    contrast(luminance(color), ground) >= CLEAR_CONTRAST || a.hypot(b) >= VIVID_CHROMA
}

/// Moves the mean of an icon to `goal`. The colors on the side of `end`, which is black or
/// white, come closer together when there is not enough room for them.
struct LightnessChange {
    mean: f32,
    goal: f32,
    end: f32,
    squeeze: f32,
}

impl LightnessChange {
    fn for_icon(pixels: &RgbaImage, ground: f32, area: f32) -> Self {
        let (goal, end) = goal_and_end(ground);
        let lightness = |pixel| Lab::from_linear(linear(color_of(pixel))).lightness;
        let mean = pixels
            .pixels()
            .map(|pixel| lightness(pixel) * opacity(pixel))
            .sum::<f32>()
            / area;
        let reach = pixels
            .pixels()
            .filter(|pixel| pixel.0[3] > 0)
            .map(|pixel| (lightness(pixel) - mean) * (end - goal).signum())
            .fold(f32::EPSILON, f32::max);
        Self {
            mean,
            goal,
            end,
            squeeze: ((end - goal).abs() / reach).min(1.),
        }
    }

    fn apply(&self, lightness: f32) -> f32 {
        let distance = lightness - self.mean;
        let is_near_end = distance * (self.end - self.goal) > 0.;
        let squeeze = if is_near_end { self.squeeze } else { 1. };
        (self.goal + distance * squeeze).clamp(0., 1.)
    }
}

/// The lightness that contrasts with the background, and the end of the scale beyond it. A
/// background too light for a lighter icon gets a darker one.
fn goal_and_end(ground: f32) -> (f32, f32) {
    let lighter = (ground + 0.05) * NEW_CONTRAST - 0.05;
    if lighter <= 1. {
        return (lighter.cbrt(), 1.);
    }
    let darker = (ground + 0.05) / NEW_CONTRAST - 0.05;
    (darker.max(0.).cbrt(), 0.)
}

impl Lab {
    fn from_linear([red, green, blue]: [f32; 3]) -> Self {
        let long = (0.412_221_46 * red + 0.536_332_55 * green + 0.051_445_995 * blue).cbrt();
        let medium = (0.211_903_5 * red + 0.680_699_5 * green + 0.107_396_96 * blue).cbrt();
        let short = (0.088_302_46 * red + 0.281_718_85 * green + 0.629_978_7 * blue).cbrt();
        Self {
            lightness: 0.210_454_26 * long + 0.793_617_8 * medium - 0.004_072_047 * short,
            a: 1.977_998_5 * long - 2.428_592_2 * medium + 0.450_593_7 * short,
            b: 0.025_904_037 * long + 0.782_771_77 * medium - 0.808_675_77 * short,
        }
    }

    fn to_linear(self) -> [f32; 3] {
        let Self { lightness, a, b } = self;
        let long = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let medium = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let short = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_94 * short,
            -1.268_438 * long + 2.609_757_4 * medium - 0.341_319_4 * short,
            -0.004_196_086_3 * long - 0.703_418_6 * medium + 1.707_614_7 * short,
        ]
    }

    /// Makes the color paler until a screen can show it, because cut channels change the hue.
    fn to_bytes(mut self) -> [u8; 3] {
        let is_shown = |lab: Self| {
            let channels = lab.to_linear();
            channels
                .iter()
                .all(|value| (-0.001..=1.001).contains(value))
        };
        while !is_shown(self) && self.a.hypot(self.b) > 0.001 {
            self.a *= 0.9;
            self.b *= 0.9;
        }
        self.to_linear().map(|value| {
            let value = value.clamp(0., 1.);
            let encoded = if value <= 0.003_130_8 {
                value * 12.92
            } else {
                1.055 * value.powf(1. / 2.4) - 0.055
            };
            (encoded * 255.).round() as u8
        })
    }
}

fn color_of(pixel: &image::Rgba<u8>) -> Rgba {
    let [blue, green, red, _] = pixel.0;
    rgba(u32::from_be_bytes([red, green, blue, 0xff]))
}

fn opacity(pixel: &image::Rgba<u8>) -> f32 {
    f32::from(pixel.0[3]) / 255.
}

fn linear(color: Rgba) -> [f32; 3] {
    [color.r, color.g, color.b].map(|value| {
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn luminance([red, green, blue]: [f32; 3]) -> f32 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// The contrast ratio of WCAG 2.
fn contrast(one: f32, other: f32) -> f32 {
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;
    use image::RgbaImage;

    use super::{contrast, linear, luminance, make_visible};

    const BAR: u32 = 0x282828;
    const SELECTED_ROW: u32 = 0x75543f;
    const LIGHT: u32 = 0xffffff;

    /// A tile with a glyph in its middle that covers `glyph_side` of 20 pixels in a row. The
    /// border around the tile is half transparent.
    fn icon(tile: u32, glyph: u32, glyph_side: u32) -> RgbaImage {
        let start = (20 - glyph_side) / 2;
        let glyph_area = start..start + glyph_side;
        RgbaImage::from_fn(20, 20, |x, y| {
            let is_glyph = glyph_area.contains(&x) && glyph_area.contains(&y);
            let [_, red, green, blue] = if is_glyph { glyph } else { tile }.to_be_bytes();
            let is_border = [x, y].iter().any(|place| [0, 19].contains(place));
            image::Rgba([blue, green, red, if is_border { 128 } else { 255 }])
        })
    }

    fn shown(mut pixels: RgbaImage, background: u32) -> RgbaImage {
        make_visible(&mut pixels, rgb(background));
        pixels
    }

    /// The color as `0xRRGGBB`.
    fn color_at(pixels: &RgbaImage, place: u32) -> u32 {
        let [blue, green, red, _] = pixels.get_pixel(place, place).0;
        u32::from_be_bytes([0, red, green, blue])
    }

    fn contrast_of(one: u32, other: u32) -> f32 {
        let luminance = |color: u32| luminance(linear(rgb(color)));
        contrast(luminance(one), luminance(other))
    }

    #[test]
    fn a_hidden_icon_becomes_clear() {
        for (color, background) in [(0x000000, BAR), (0x16234f, BAR), (LIGHT, LIGHT)] {
            let before = icon(color, color, 6);
            let after = shown(before.clone(), background);
            let new = color_at(&after, 10);
            assert!(contrast_of(new, background) > 6., "{new:06x}");
            for (old, new) in before.pixels().zip(after.pixels()) {
                assert_eq!(old.0[3], new.0[3], "the transparency changed");
            }
        }
        let gray = color_at(&shown(icon(0, 0, 6), BAR), 10);
        assert!(contrast_of(gray, SELECTED_ROW) > 3., "{gray:06x}");
        assert_eq!(gray, 0xb3b3b3);
    }

    #[test]
    fn a_changed_icon_keeps_its_hue_and_its_details() {
        let blue = color_at(&shown(icon(0x16234f, 0x16234f, 6), BAR), 10).to_be_bytes();
        assert!(blue[3] > blue[2] && blue[2] > blue[1], "{blue:02x?}");

        let detailed = shown(icon(0x101010, 0x303030, 6), BAR);
        let (tile, glyph) = (color_at(&detailed, 2), color_at(&detailed, 10));
        assert!(contrast_of(tile, glyph) > 1.3, "{tile:06x} {glyph:06x}");
        assert!(glyph > tile);
    }

    #[test]
    fn a_visible_icon_keeps_its_colors() {
        let black_tile_with_thin_glyph = icon(0x000000, 0xffffff, 5);
        let white_tile_with_letter = icon(0xffffff, 0x000000, 8);
        let colored = icon(0xe01e5a, 0x36c5f0, 10);
        let yellow = icon(0xecb22e, 0xecb22e, 6);
        for icon in [
            black_tile_with_thin_glyph,
            white_tile_with_letter,
            colored,
            yellow,
        ] {
            for background in [BAR, LIGHT] {
                assert_eq!(shown(icon.clone(), background), icon);
            }
        }
        let clear = icon(0, 0, 6);
        assert_eq!(shown(clear.clone(), LIGHT), clear);
    }

    #[test]
    fn an_empty_icon_stays_empty() {
        let empty = RgbaImage::new(4, 4);
        assert_eq!(shown(empty.clone(), BAR), empty);
    }
}
