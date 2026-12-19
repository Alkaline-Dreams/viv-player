//! Playlist covers: icons on gradients, collages and custom images.

use std::sync::Arc;

use gpui::{Div, ObjectFit, div, linear_color_stop, linear_gradient, prelude::*, px, rgb};

use crate::{
    library::{PlaylistCoverMode, PlaylistGradient, UserPlaylist},
    settings::palette,
    theme::{CORNER, text_on},
    ui::{color_picker::blend_rgb, decoded_images::art_at, icons::icon},
};

/// Diagonal gradient fill for a playlist cover tile.
pub(crate) fn gradient_bg(gradient: PlaylistGradient) -> gpui::Background {
    let p = palette();
    let (start, end) = gradient.stops(p.accent);
    linear_gradient(
        135.,
        linear_color_stop(rgb(start), 0.),
        linear_color_stop(rgb(end), 1.),
    )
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
                return base.child(
                    art_at(img_arc, size)
                        .size_full()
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
                let cells: [Arc<gpui::Image>; 4] = match grid_thumbs.len() {
                    2 => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[0].clone(),
                    ],
                    3 => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[2].clone(),
                        grid_thumbs[0].clone(),
                    ],
                    _ => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[2].clone(),
                        grid_thumbs[3].clone(),
                    ],
                };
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
    base.bg(gradient_bg(pl.gradient))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(pl.icon.icon(), size * 0.46, text_on(mid)))
}
