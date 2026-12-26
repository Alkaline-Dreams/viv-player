//! Playlist covers: icons on gradients, collages and custom images.

use std::sync::Arc;

use gpui::{Div, Hsla, ObjectFit, div, linear_color_stop, linear_gradient, prelude::*, px, rgb};

use crate::{
    library::{ImageFilter, PlaylistCoverMode, PlaylistGradient, UserPlaylist},
    settings::palette,
    theme::{CORNER, icon_on, with_alpha},
    ui::{
        color_picker::blend_rgb,
        cover_shadow::{Spot, shadow_at},
        decoded_images::{art_at, may_be_see_through, pixel_art_at},
        icons::{Icon, icon},
    },
};

/// Fill `tile` with a gradient: diagonal, with a third color lighting the top
/// right corner.
pub(crate) fn with_gradient(tile: Div, gradient: PlaylistGradient) -> Div {
    let accent = palette().accent;
    let (start, end) = gradient.stops(accent);
    let blend = |angle, from: Hsla, starts_at, to: Hsla| {
        linear_gradient(
            angle,
            linear_color_stop(from, starts_at),
            linear_color_stop(to, 1.),
        )
    };
    tile.bg(blend(135., rgb(start).into(), 0., rgb(end).into()))
        .children(gradient.glow(accent).map(|glow| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(CORNER))
                .bg(blend(45., with_alpha(glow, 0.), 0.3, with_alpha(glow, 0.8)))
        }))
}

/// Which of a playlist's two or more covers go in its four corners: the top
/// left and right, then the bottom ones.
pub(super) fn grid_cells(thumbs: &[Arc<gpui::Image>]) -> [&Arc<gpui::Image>; 4] {
    match thumbs.len() {
        2 => [0, 1, 1, 0],
        3 => [0, 1, 2, 0],
        _ => [0, 1, 2, 3],
    }
    .map(|ix| &thumbs[ix])
}

/// The shadow of a playlist's cover of `size` pixels, to go behind it.
pub(crate) fn playlist_cover_shadow(
    pl: &UserPlaylist,
    grid_thumbs: &[Arc<gpui::Image>],
    custom_img: Option<&Arc<gpui::Image>>,
    size: f32,
) -> Div {
    let whole = Spot::square(size);
    let single = match pl.cover_mode {
        PlaylistCoverMode::Image(_) => custom_img,
        // Nothing's see-through in most of them, and one shadow is enough.
        PlaylistCoverMode::Grid
            if grid_thumbs.len() >= 2 && grid_thumbs.iter().take(4).any(may_be_see_through) =>
        {
            let half = size / 2.;
            let corners = [(0., 0.), (half, 0.), (0., half), (half, half)];
            return div().absolute().top_0().left_0().children(
                grid_cells(grid_thumbs)
                    .into_iter()
                    .zip(corners)
                    .map(|(cover, (left, top))| {
                        let spot = Spot {
                            left,
                            top,
                            width: half,
                            height: half,
                        };
                        shadow_at(Some(cover), spot, size, false)
                    }),
            );
        }
        PlaylistCoverMode::Grid if grid_thumbs.len() == 1 => grid_thumbs.first(),
        PlaylistCoverMode::Grid | PlaylistCoverMode::Icon => None,
    };
    shadow_at(single, whole, size, false)
}

pub(crate) fn render_playlist_cover_box(
    pl: &UserPlaylist,
    grid_thumbs: &[Arc<gpui::Image>],
    custom_img: Option<Arc<gpui::Image>>,
    size: f32,
) -> Div {
    let base = div()
        .size(px(size))
        .flex_none()
        .rounded(px(CORNER))
        .overflow_hidden();

    match &pl.cover_mode {
        PlaylistCoverMode::Image(_) => {
            if let Some(img_arc) = custom_img {
                let art = match pl.image_filter {
                    ImageFilter::Smooth => art_at(img_arc, size),
                    ImageFilter::Nearest => pixel_art_at(img_arc, size),
                };
                return base.child(
                    art.size_full()
                        .rounded(px(CORNER))
                        .object_fit(ObjectFit::Cover),
                );
            }
        }
        PlaylistCoverMode::Grid => {
            if grid_thumbs.len() == 1 {
                return base.child(
                    art_at(grid_thumbs[0].clone(), size)
                        .size_full()
                        .rounded(px(CORNER))
                        .object_fit(ObjectFit::Cover),
                );
            } else if grid_thumbs.len() >= 2 {
                let cells = grid_cells(grid_thumbs).map(Clone::clone);
                let half = size / 2.;
                let quad = |t: Arc<gpui::Image>, corner: u8| {
                    let img_el = art_at(t, half).size_full().object_fit(ObjectFit::Cover);
                    let img_el = match corner {
                        0 => img_el.rounded_tl(px(CORNER)),
                        1 => img_el.rounded_tr(px(CORNER)),
                        2 => img_el.rounded_bl(px(CORNER)),
                        _ => img_el.rounded_br(px(CORNER)),
                    };
                    div()
                        .size(px(half))
                        .flex_none()
                        .overflow_hidden()
                        .child(img_el)
                };
                return base
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .h(px(half))
                            .child(quad(cells[0].clone(), 0))
                            .child(quad(cells[1].clone(), 1)),
                    )
                    .child(
                        div()
                            .flex()
                            .h(px(half))
                            .child(quad(cells[2].clone(), 2))
                            .child(quad(cells[3].clone(), 3)),
                    );
            }
        }
        PlaylistCoverMode::Icon => {}
    }

    let (start, end) = pl.gradient.stops(palette().accent);
    let mid = blend_rgb(start, end, 0.5);
    with_gradient(base.relative(), pl.gradient)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(pl.icon.icon(), size * 0.46, icon_on(mid)))
}

/// Favorites, among the playlists.
pub(super) fn favorites_cover(size: f32) -> Div {
    let gradient = PlaylistGradient::Accent;
    let (start, end) = gradient.stops(palette().accent);
    let tile = div()
        .relative()
        .size(px(size))
        .flex_none()
        .rounded(px(CORNER))
        .overflow_hidden();
    with_gradient(tile, gradient)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(
            Icon::HeartFilled,
            size * 0.46,
            icon_on(blend_rgb(start, end, 0.5)),
        ))
}
