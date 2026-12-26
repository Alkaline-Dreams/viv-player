//! The page of an album, artist or playlist on a phone, whose cover, buttons and
//! sort bar scroll along with the songs.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, AvailableSpace, Bounds, ContentMask, Pixels, SharedString, UniformList, canvas,
    div, point, prelude::*, px, size,
};

use crate::{
    app::{MusicPlayer, state::NavView},
    theme::scaled,
};

/// Side of the cover at the top of such a page.
pub(super) const PAGE_COVER: f32 = 204.;

/// How far the page is scrolled when its large title starts to go under the bar
/// above it, and how much further until it's gone.
const TITLE_FROM: f32 = PAGE_COVER + 28.;
const TITLE_HEIGHT: f32 = 32.;

/// How far above the page the cover's shadow may go, for a page scrolled this far.
/// The cover itself, which starts 16 pixels down, may not.
fn room_above(scrolled: f32) -> f32 {
    (48. - 3. * scrolled).max(0.)
}

/// How much of the large title is gone, from 0 to 1.
fn title_gone(scrolled: f32) -> f32 {
    ((scrolled - scaled(TITLE_FROM)) / scaled(TITLE_HEIGHT)).clamp(0., 1.)
}

impl MusicPlayer {
    /// The open page scrolls as a whole.
    fn page_scrolls_whole(&self) -> bool {
        self.compact_layout()
            && matches!(
                self.nav,
                NavView::AlbumDetail(_) | NavView::ArtistDetail(_) | NavView::Playlist(_)
            )
    }

    /// How far such a page is scrolled, or 0 for others.
    pub(super) fn whole_page_scrolled(&self) -> f32 {
        if !self.page_scrolls_whole() {
            return 0.;
        }
        let list = self.library_scroll.0.borrow();
        (-f32::from(list.base_handle.offset().y)).max(0.)
    }

    /// What such a page is of, and how visible that is in the bar above it. It's
    /// there once the page's own title isn't.
    pub(super) fn scrolled_title(&self) -> Option<(SharedString, f32)> {
        let gone = title_gone(self.whole_page_scrolled());
        if gone <= 0. {
            return None;
        }
        let cache = &self.view_cache;
        let title = match &self.nav {
            NavView::AlbumDetail(key) => {
                let album = cache.all_albums.iter().find(|a| a.key == *key)?;
                album.title.clone()
            }
            NavView::ArtistDetail(key) => {
                let artist = cache.all_artists.iter().find(|a| a.key == *key)?;
                artist.name.clone()
            }
            NavView::Playlist(ix) => self.library_store.playlists.get(*ix)?.name.clone().into(),
            _ => return None,
        };
        Some((title, gone))
    }

    /// Songs in a `list` that scrolls with `library_scroll`, with a `header` above
    /// the first one that scrolls along.
    pub(super) fn with_header(&self, header: AnyElement, list: UniformList) -> AnyElement {
        let handle = self.library_scroll.0.borrow().base_handle.clone();
        let songs_from: Rc<Cell<Pixels>> = self.songs_from.clone();
        canvas(
            move |bounds, window, cx| {
                // Or it would be as wide as all of an artist's albums side by side.
                let header = div().w(bounds.size.width).child(header);
                let mut header = header.into_any_element();
                let space = size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::MinContent,
                );
                let height = header.layout_as_root(space, window, cx).height.ceil();
                songs_from.set(height);
                let mut list = list.size_full().with_space_above(height).into_any_element();
                list.layout_as_root(bounds.size.into(), window, cx);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    list.prepaint_at(bounds.origin, window, cx);
                });
                // Now it knows how far it can be scrolled.
                let scroll = handle.offset().y;
                let above = px(room_above(-f32::from(scroll)));
                let mask = ContentMask {
                    bounds: Bounds::from_corners(
                        bounds.origin - point(px(0.), above),
                        bounds.bottom_right(),
                    ),
                };
                window.with_content_mask(Some(mask), |window| {
                    header.prepaint_at(bounds.origin + point(px(0.), scroll), window, cx);
                });
                (header, list, mask)
            },
            |bounds, (mut header, mut list, mask), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    list.paint(window, cx);
                });
                window.with_content_mask(Some(mask), |window| header.paint(window, cx));
            },
        )
        .w_full()
        .flex_1()
        .min_h_0()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shadow_goes_above_the_page() {
        assert_eq!(room_above(0.), 48.);
        // By then the cover is at the edge.
        assert_eq!(room_above(16.), 0.);
        assert_eq!(room_above(500.), 0.);
    }

    #[test]
    fn the_title_moves_to_the_bar() {
        let from = scaled(TITLE_FROM);
        assert_eq!((title_gone(0.), title_gone(from)), (0., 0.));
        assert_eq!(title_gone(from + scaled(TITLE_HEIGHT)), 1.);
    }
}
