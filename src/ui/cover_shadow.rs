//! Shadows behind covers. Most are a blurred rectangle, which costs next to
//! nothing. That would show through a cover with see-through parts, so such a
//! cover casts one in the shape of what can be seen of it.

use std::sync::Arc;

use gpui::{BoxShadow, Div, Image, ObjectFit, RenderImage, div, img, prelude::*, px};
use image::{DynamicImage, GrayImage, Luma, Rgba, RgbaImage, imageops};

use crate::{
    theme::{CORNER, with_alpha},
    ui::decoded_images::{Outline, outline_shadow},
};

/// Side of a cover that the shadows are made for.
const FULL_SIZE: f32 = 176.;

/// One of the shadows behind a cover, for one of [`FULL_SIZE`] pixels.
struct Layer {
    down: f32,
    blur: f32,
    alpha: f32,
}

/// For depth.
const WIDE: Layer = Layer {
    down: 10.,
    blur: 28.,
    alpha: 0.45,
};
/// Around the edge.
const TIGHT: Layer = Layer {
    down: 2.,
    blur: 6.,
    alpha: 0.3,
};

/// How large the shadow of a cover of `side` pixels is, next to the above.
fn lift(side: f32) -> f32 {
    // Small covers aren't as far off the page.
    (side / FULL_SIZE).clamp(0.4, 1.4)
}

/// Behind something solid, the size of a cover of `side` pixels.
pub(super) fn cover_shadow(side: f32) -> Vec<BoxShadow> {
    let lift = lift(side);
    [WIDE, TIGHT]
        .map(|layer| {
            let color = with_alpha(0x000000, layer.alpha);
            BoxShadow::new(px(0.), px(layer.down * lift), color).blur_radius(px(layer.blur * lift))
        })
        .into()
}

/// How many pixels the longer edge of a cover has in an image of its shadow.
/// It's blurry, so it can be stretched.
const OUTLINE_PX: u32 = 128;

/// How far a shadow reaches next to the size of its cover, in steps of 9%, so
/// that a cover whose size changes doesn't need another one all the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Reach(i32);

impl Reach {
    /// For a cover whose longer edge has `longest` pixels, with the shadow of
    /// one of `side` pixels.
    fn new(longest: f32, side: f32) -> Self {
        let lift = lift(side) / longest.max(1.) * OUTLINE_PX as f32;
        Self((lift.log2() * 8.).round() as i32)
    }

    /// Like [`lift`], for the image.
    fn lift(self) -> f32 {
        (self.0 as f32 / 8.).exp2()
    }

    /// The room for the shadow on each side of the cover in the image.
    fn room(self) -> u32 {
        ((WIDE.down + 2.5 * WIDE.blur) * self.lift()).ceil() as u32
    }
}

/// The shadow of what can be seen of an image, or `None` if that's all of it.
/// It's of the square in the middle, unless `whole`.
pub fn draw_shadow(cover: &DynamicImage, reach: Reach, whole: bool) -> Option<RgbaImage> {
    let (width, height) = (cover.width(), cover.height());
    let square = width.min(height);
    let (width, height) = if whole {
        (width, height)
    } else {
        (square, square)
    };
    let (left, top) = ((cover.width() - width) / 2, (cover.height() - height) / 2);
    let rgba = cover.to_rgba8();
    let seen = GrayImage::from_fn(width, height, |x, y| {
        Luma([rgba.get_pixel(left + x, top + y).0[3]])
    });
    let scale = OUTLINE_PX as f32 / width.max(height).max(1) as f32;
    let scaled = |length: u32| ((length as f32 * scale).round() as u32).max(1);
    let seen = imageops::resize(
        &seen,
        scaled(width),
        scaled(height),
        imageops::FilterType::Triangle,
    );
    if seen.pixels().all(|px| px.0[0] >= 250) {
        return None;
    }

    let room = reach.room();
    let (width, height) = (seen.width() + 2 * room, seen.height() + 2 * room);
    let layer = |layer: &Layer| {
        let mut shadow = GrayImage::new(width, height);
        let down = room + (layer.down * reach.lift()).round() as u32;
        imageops::replace(&mut shadow, &seen, i64::from(room), i64::from(down));
        imageops::blur(&shadow, layer.blur * reach.lift())
    };
    let (wide, tight) = (layer(&WIDE), layer(&TIGHT));
    Some(RgbaImage::from_fn(width, height, |x, y| {
        let through = |shadow: &GrayImage, layer: &Layer| {
            1. - layer.alpha * f32::from(shadow.get_pixel(x, y).0[0]) / 255.
        };
        let alpha = 1. - through(&wide, &WIDE) * through(&tight, &TIGHT);
        Rgba([0, 0, 0, (alpha * 255.).round() as u8])
    }))
}

/// Where a cover is that casts a shadow, inside of what it's put in.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) width: f32,
    pub(super) height: f32,
}

impl Spot {
    pub(super) fn square(side: f32) -> Self {
        Self {
            left: 0.,
            top: 0.,
            width: side,
            height: side,
        }
    }
}

/// An image of a shadow, stretched to go behind a cover at `spot`.
fn stretched(shadow: Arc<RenderImage>, reach: Reach, spot: Spot) -> Div {
    let pixel = spot.width.max(spot.height) / OUTLINE_PX as f32;
    let room = reach.room() as f32 * pixel;
    // The outermost pixels are blended with those of whatever image is next to
    // this one on the GPU, which would show as a line around the shadow.
    let cut = pixel.ceil();
    let (width, height) = (spot.width + 2. * room, spot.height + 2. * room);
    div()
        .absolute()
        .left(px(spot.left - room + cut))
        .top(px(spot.top - room + cut))
        .w(px(width - 2. * cut))
        .h(px(height - 2. * cut))
        .overflow_hidden()
        .child(
            img(shadow)
                .absolute()
                .left(px(-cut))
                .top(px(-cut))
                .w(px(width))
                .h(px(height))
                .object_fit(ObjectFit::Fill),
        )
}
/// The shadow of `cover` at `spot`, as if it was `side` pixels large, on its
/// own. Without a cover it's that of a tile. `whole` is for a cover that isn't
/// cropped to a square.
pub(super) fn shadow_at(cover: Option<&Arc<Image>>, spot: Spot, side: f32, whole: bool) -> Div {
    let reach = Reach::new(spot.width.max(spot.height), side);
    shadow_with(cover, spot, side, whole, reach)
}

/// Like [`shadow_at`], but one in the shape of its cover reaches as far as that
/// of a cover of `drawn_side` pixels, so that a cover that changes its size
/// doesn't need a new one each time.
pub(super) fn stretched_shadow_at(
    cover: &Arc<Image>,
    spot: Spot,
    side: f32,
    drawn_side: f32,
) -> Div {
    let longest = spot.width.max(spot.height) / side.max(1.) * drawn_side;
    let reach = Reach::new(longest, drawn_side);
    shadow_with(Some(cover), spot, side, true, reach)
}

/// Have the shadow of a cover ready that isn't cropped, whose longer edge has
/// `longest` pixels in a square of `side`.
pub(super) fn keep_shadow(cover: &Arc<Image>, longest: f32, side: f32) {
    outline_shadow(cover, Reach::new(longest, side), true);
}

fn shadow_with(
    cover: Option<&Arc<Image>>,
    spot: Spot,
    side: f32,
    whole: bool,
    reach: Reach,
) -> Div {
    let outline = cover.map_or(Outline::Solid, |cover| outline_shadow(cover, reach, whole));
    let layer = div().absolute();
    match outline {
        Outline::Solid => layer
            .left(px(spot.left))
            .top(px(spot.top))
            .w(px(spot.width))
            .h(px(spot.height))
            .rounded(px(CORNER))
            .shadow(cover_shadow(side)),
        Outline::Drawn(shadow, reach) => {
            layer.top_0().left_0().child(stretched(shadow, reach, spot))
        }
        Outline::Unknown => layer,
    }
}

/// `tile` with the shadow of the square `cover` on it, or its own without one.
pub(super) fn with_shadow(tile: impl IntoElement, cover: Option<&Arc<Image>>, side: f32) -> Div {
    div()
        .relative()
        .flex_none()
        .child(shadow_at(cover, Spot::square(side), side, false))
        .child(tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disc on nothing, or on white.
    fn disc(side: u32, corner: [u8; 4]) -> DynamicImage {
        let half = side as f32 / 2.;
        DynamicImage::ImageRgba8(RgbaImage::from_fn(side, side, |x, y| {
            let away = (x as f32 - half).hypot(y as f32 - half);
            Rgba(if away < half * 0.6 {
                [200, 40, 40, 255]
            } else {
                corner
            })
        }))
    }

    #[test]
    fn only_see_through_covers_need_a_shape() {
        let reach = Reach::new(176., 176.);
        assert!(draw_shadow(&disc(300, [255; 4]), reach, false).is_none());
        assert!(draw_shadow(&disc(300, [0; 4]), reach, false).is_some());
    }

    #[test]
    fn a_shadow_is_under_what_can_be_seen() {
        let reach = Reach::new(176., 176.);
        let shadow = draw_shadow(&disc(300, [0; 4]), reach, false).unwrap();
        let room = reach.room();
        assert_eq!(shadow.width(), OUTLINE_PX + 2 * room);
        let alpha = |x: u32, y: u32| shadow.get_pixel(x, y).0[3];
        let middle = room + OUTLINE_PX / 2;
        // Dark under the disc, and a lot less where the cover's corner is.
        assert!(alpha(middle, middle) > 3 * alpha(room, room));
        // It's lower than the cover, and gone before the image ends.
        assert!(alpha(middle, room + OUTLINE_PX) > alpha(middle, room));
        assert!(
            (0..shadow.width()).all(|x| alpha(x, 0) <= 1 && alpha(x, shadow.height() - 1) <= 1)
        );
    }

    #[test]
    fn a_wide_cover_is_cropped_unless_whole() {
        let wide = DynamicImage::ImageRgba8(RgbaImage::new(400, 200));
        let reach = Reach::new(176., 176.);
        let size = |whole| {
            let shadow = draw_shadow(&wide, reach, whole).unwrap();
            (
                shadow.width() - 2 * reach.room(),
                shadow.height() - 2 * reach.room(),
            )
        };
        assert_eq!(size(false), (128, 128));
        assert_eq!(size(true), (128, 64));
    }

    #[test]
    fn similar_sizes_share_a_shadow() {
        assert_eq!(Reach::new(300., 300.), Reach::new(306., 306.));
        let exact = lift(300.) / 300. * OUTLINE_PX as f32;
        assert!((Reach::new(300., 300.).lift() / exact - 1.).abs() < 0.05);
    }
}
