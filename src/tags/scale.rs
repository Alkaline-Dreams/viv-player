//! Scaling covers smoothly.
//!
//! A see-through pixel still has a color, usually black or white, which mustn't
//! get mixed into the ones beside it: that would outline whatever is on the
//! cover. So colors count for as much as can be seen of them.

use image::{
    DynamicImage, Rgba, Rgba32FImage, RgbaImage,
    imageops::{self, FilterType},
};

/// Scale an image up or down to this size.
pub fn smooth(image: &DynamicImage, width: u32, height: u32) -> DynamicImage {
    // Area-average huge covers down to 2x first (fast, alias-free), then
    // finish with Lanczos3 so the final pixels stay crisp.
    let far = image.width() > width * 2 && image.height() > height * 2;
    if !is_see_through(image) {
        return if far {
            image.thumbnail_exact(width * 2, height * 2).resize_exact(
                width,
                height,
                FilterType::Lanczos3,
            )
        } else {
            image.resize_exact(width, height, FilterType::Lanczos3)
        };
    }

    let mut rgba = image.to_rgba8();
    for px in rgba.pixels_mut() {
        let [.., a] = px.0;
        for color in &mut px.0[..3] {
            *color = ((u16::from(*color) * u16::from(a) + 127) / 255) as u8;
        }
    }
    if far {
        rgba = imageops::thumbnail(&rgba, width * 2, height * 2);
    }
    // Lanczos goes past the brightest there is beside an edge. At half strength
    // there's room for that, so that color and alpha still go together.
    let half = Rgba32FImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        Rgba(rgba.get_pixel(x, y).0.map(|v| f32::from(v) / 510.))
    });
    let scaled = imageops::resize(&half, width, height, FilterType::Lanczos3);
    let mut done = RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = scaled.get_pixel(x, y).0;
        let alpha = (a * 510.).round().min(255.) as u8;
        if alpha == 0 {
            return Rgba([0; 4]);
        }
        let color = |v: f32| (v / a * 255.).round().min(255.) as u8;
        Rgba([color(r), color(g), color(b), alpha])
    });
    color_around_edges(&mut done);
    DynamicImage::ImageRgba8(done)
}

/// Like [`smooth`], keeping its shape: the longer side gets this many pixels.
pub fn smooth_within(image: &DynamicImage, longest: u32) -> DynamicImage {
    let scale = f64::from(longest) / f64::from(image.width().max(image.height()).max(1));
    let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    smooth(image, side(image.width()), side(image.height()))
}

pub fn is_see_through(image: &DynamicImage) -> bool {
    match image {
        DynamicImage::ImageRgba8(rgba) => rgba.pixels().any(|px| px.0[3] < 255),
        _ => image.color().has_alpha() && image.to_rgba8().pixels().any(|px| px.0[3] < 255),
    }
}

/// Give the invisible pixels next to visible ones their color. Drawing an image
/// between its pixels blends the two.
pub fn color_around_edges(image: &mut RgbaImage) {
    let (width, height) = image.dimensions();
    let mut colored: Vec<bool> = image.pixels().map(|px| px.0[3] > 0).collect();
    let at = |x: u32, y: u32| (y * width + x) as usize;
    for _ in 0..2 {
        let mut found = Vec::new();
        for (x, y, _) in image
            .enumerate_pixels()
            .filter(|&(x, y, _)| !colored[at(x, y)])
        {
            let (mut sum, mut count) = ([0_u32; 3], 0);
            for near_y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for near_x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    if colored[at(near_x, near_y)] {
                        let near = image.get_pixel(near_x, near_y).0;
                        for (sum, color) in sum.iter_mut().zip(near) {
                            *sum += u32::from(color);
                        }
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let [r, g, b] = sum.map(|sum| (sum / count) as u8);
                found.push((x, y, Rgba([r, g, b, 0])));
            }
        }
        for (x, y, color) in found {
            image.put_pixel(x, y, color);
            colored[at(x, y)] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREEN: [u8; 3] = [60, 180, 110];

    /// A green band on see-through pixels of another color.
    fn band(side: u32, around: [u8; 3]) -> DynamicImage {
        let [r, g, b] = GREEN;
        DynamicImage::ImageRgba8(RgbaImage::from_fn(side, side, |_, y| {
            if (side * 3 / 10..side * 7 / 10).contains(&y) {
                Rgba([r, g, b, 255])
            } else {
                Rgba([around[0], around[1], around[2], 0])
            }
        }))
    }

    #[test]
    fn what_cannot_be_seen_leaves_no_outline() {
        for around in [[0; 3], [255; 3]] {
            for (from, to) in [(900, 172), (300, 172), (100, 172)] {
                let scaled = smooth(&band(from, around), to, to).into_rgba8();
                for px in scaled.pixels().filter(|px| px.0[3] >= 16) {
                    let off = |i: usize| px.0[i].abs_diff(GREEN[i]);
                    assert!(off(0).max(off(1)).max(off(2)) <= 8, "{px:?} {from} to {to}");
                }
                // And the pixels around it are ready to be blended with.
                let column: Vec<_> = (0..to).map(|y| scaled.get_pixel(0, y).0).collect();
                let first = column.iter().position(|px| px[3] > 0).unwrap();
                assert!(column[first - 1][1] > 0);
            }
        }
    }

    #[test]
    fn it_keeps_its_shape() {
        let wide = smooth_within(&DynamicImage::new_rgb8(400, 200), 100);
        assert_eq!((wide.width(), wide.height()), (100, 50));
    }
}
