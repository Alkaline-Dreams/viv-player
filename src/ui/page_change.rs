//! The transitions between pages. A page fades in as it moves a little: from
//! below or above, whichever way it is in the sidebar, or from the right for an
//! album or artist, and from the left on the way back from one. The queue rises
//! from the player bar. The lyrics come in line by line over their background,
//! which only fades: see [`crate::lyrics::swap`]. The page that was open fades
//! out meanwhile.

use std::{
    mem,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Context, ScrollHandle, UniformListScrollHandle, Window, div, prelude::*, px,
};

use crate::{
    app::{
        MusicPlayer,
        state::{HistoryList, NavView, PlaylistViewCache},
    },
    lyrics::swap::{Entrance, Start},
    theme::scaled,
    ui::{smooth_scroll::SmoothScroll, topbar::TOPBAR_HEIGHT},
};

/// How long a page takes to fade out.
const LEAVE: Duration = Duration::from_millis(100);

/// How a page comes in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    /// How far to the right of its place and below it starts (unscaled).
    from: (f32, f32),
    /// How long it takes to get there.
    moving: Duration,
    /// How long it takes to fade in.
    fading: Duration,
}

impl Way {
    const fn new(from: (f32, f32), moving: u64, fading: u64) -> Self {
        Self {
            from,
            moving: Duration::from_millis(moving),
            fading: Duration::from_millis(fading),
        }
    }

    /// From `from` to `to`, which is where `back` leads or not. None if it's
    /// about the same page.
    fn between(from: &NavView, to: &NavView, back: bool, compact: bool) -> Option<Self> {
        if compact {
            let side = |dir: f32| Self::new((20. * dir, 0.), 190, 140);
            let (was, is) = (mobile_tab(from), mobile_tab(to));
            return Some(match to {
                NavView::Lyrics => Self::new((0., 0.), 0, 160),
                _ if *from == NavView::Lyrics => Self::new((0., 0.), 0, 120),
                _ if mobile_subpage(to) => side(if back { -1. } else { 1. }),
                _ if mobile_subpage(from) && (back || was == is) => side(-1.),
                _ if was == is => return None,
                _ => side(if is > was { 1. } else { -1. }),
            });
        }
        let beside = |side: f32| Self::new((32. * side, 0.), 260, 180);
        let (was, is) = (place(from), place(to));
        Some(match to {
            NavView::Lyrics => Self::new((0., 0.), 0, 220),
            NavView::Queue => Self::new((0., 36.), 320, 220),
            // They were in front of it.
            _ if comes_in(from) => Self::new((0., 0.), 0, 140),
            _ if inside(to) => beside(if back && inside(from) { -1. } else { 1. }),
            _ if inside(from) && (back || was == is) => beside(-1.),
            _ if was == is => return None,
            _ => Self::new((0., if is > was { 24. } else { -24. }), 260, 180),
        })
    }
}

/// Bottom-tab index on mobile, so tab switches slide horizontally.
fn mobile_tab(page: &NavView) -> usize {
    match page {
        NavView::Songs | NavView::Lyrics => 0,
        NavView::Albums | NavView::AlbumDetail(_) => 1,
        NavView::Artists | NavView::ArtistDetail(_) => 2,
        NavView::Library
        | NavView::Favorites
        | NavView::History(_)
        | NavView::Stats
        | NavView::Playlist(_) => 3,
        NavView::Queue => 4,
    }
}

/// Pages pushed inside a mobile tab rather than switching top-level tabs.
fn mobile_subpage(page: &NavView) -> bool {
    matches!(
        page,
        NavView::AlbumDetail(_)
            | NavView::ArtistDetail(_)
            | NavView::Favorites
            | NavView::History(_)
            | NavView::Stats
            | NavView::Playlist(_)
    )
}

/// These pages come in over the others, and go away again.
fn comes_in(page: &NavView) -> bool {
    matches!(page, NavView::Lyrics | NavView::Queue)
}

/// One album or artist.
fn inside(page: &NavView) -> bool {
    matches!(page, NavView::AlbumDetail(_) | NavView::ArtistDetail(_))
}

/// These have a cover at the top, whose shadow reaches behind the bar above.
fn has_cover(page: &NavView) -> bool {
    inside(page) || matches!(page, NavView::Playlist(_))
}

/// How far down the sidebar a page is.
fn place(page: &NavView) -> usize {
    match page {
        NavView::Songs | NavView::Lyrics | NavView::Queue => 0,
        NavView::Albums | NavView::AlbumDetail(_) => 1,
        NavView::Artists | NavView::ArtistDetail(_) => 2,
        NavView::Library => 3,
        NavView::Favorites => 4,
        NavView::History(_) => 5,
        NavView::Stats => 6,
        NavView::Playlist(ix) => 7 + ix,
    }
}

/// The color at the top of a page.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Wash {
    /// On the left and right, or none for a hint of the accent color.
    pub(crate) colors: Option<(u32, u32)>,
    /// Unscaled.
    pub(crate) height: f32,
}

/// What pages of the same kind share, as the one that was just left had it.
struct Kept {
    library_scroll: UniformListScrollHandle,
    grid_scroll: UniformListScrollHandle,
    artist_albums_smooth: SmoothScroll,
    history: Option<(HistoryList, Arc<[usize]>)>,
    artist_albums: Option<(String, Vec<usize>)>,
    artist_songs: Option<(String, Arc<[usize]>)>,
    playlist: Option<PlaylistViewCache>,
}

/// The page that was open, on its way out.
pub(crate) struct PageChange {
    from: NavView,
    /// None once that page can't be drawn anymore.
    kept: Option<Kept>,
    way: Way,
    /// The lyrics have none.
    wash: Option<Wash>,
    /// How visible it was, if it hadn't quite come in yet.
    visible: f32,
    since: Instant,
}

/// How far along something is that takes `time`, from 0 to 1.
pub(super) fn part(since: Duration, time: Duration) -> f32 {
    (since.as_secs_f32() / time.as_secs_f32()).min(1.)
}

/// How much of its way a page still has to go, from 1 to 0: quick at first, then
/// settling.
fn left_to_go(since: Duration, time: Duration, compact: bool) -> f32 {
    if since >= time {
        return 0.;
    }
    // Phones have less far to go, in less time.
    (1. - part(since, time)).powi(if compact { 3 } else { 4 })
}

/// These have the same buttons above them.
fn lists_songs(page: &NavView) -> bool {
    matches!(
        page,
        NavView::Songs | NavView::Favorites | NavView::History(_)
    )
}

impl MusicPlayer {
    /// Another page is about to be opened from the one that's open now, maybe by
    /// going `back`.
    pub(crate) fn begin_page_change(&mut self, to: &NavView, back: bool) {
        let visible = self.page_opacity();
        self.end_page_change();
        // Full screen already shows the lyrics, and the window is about to change.
        if self.full_view.window_is_full {
            return;
        }
        let Some(way) = Way::between(&self.nav, to, back, self.compact_layout()) else {
            return;
        };
        let compact = self.compact_layout();
        let kept = self.keep_page();
        self.page_change = Some(PageChange {
            wash: self.page_wash(),
            visible,
            from: self.nav.clone(),
            kept: (!compact).then_some(kept),
            way,
            since: Instant::now(),
        });
        if *to == NavView::Lyrics {
            self.lyrics_entered = Some(Entrance::Opened(Instant::now(), Start::Waiting));
        }
    }

    /// Set aside what the open page shares with others. The next starts over.
    fn keep_page(&mut self) -> Kept {
        let (library, grid) = (
            UniformListScrollHandle::new(),
            UniformListScrollHandle::new(),
        );
        self.library_smooth = SmoothScroll::new(library.0.borrow().base_handle.clone());
        self.grid_smooth = SmoothScroll::new(grid.0.borrow().base_handle.clone());
        let cache = &mut self.view_cache;
        Kept {
            library_scroll: mem::replace(&mut self.library_scroll, library),
            grid_scroll: mem::replace(&mut self.grid_scroll, grid),
            artist_albums_smooth: mem::replace(
                &mut self.artist_albums_smooth,
                SmoothScroll::across(ScrollHandle::new()),
            ),
            history: cache.history.take(),
            artist_albums: cache.artist_albums.take(),
            artist_songs: cache.artist_songs.take(),
            playlist: cache.playlist.take(),
        }
    }

    /// Trade that for what the open page has, or back.
    fn swap_kept(&mut self, kept: &mut Kept) {
        let cache = &mut self.view_cache;
        mem::swap(&mut self.library_scroll, &mut kept.library_scroll);
        mem::swap(&mut self.grid_scroll, &mut kept.grid_scroll);
        mem::swap(
            &mut self.artist_albums_smooth,
            &mut kept.artist_albums_smooth,
        );
        mem::swap(&mut cache.history, &mut kept.history);
        mem::swap(&mut cache.artist_albums, &mut kept.artist_albums);
        mem::swap(&mut cache.artist_songs, &mut kept.artist_songs);
        mem::swap(&mut cache.playlist, &mut kept.playlist);
    }

    /// The songs changed, so the lists of the page that was just left are wrong.
    pub(crate) fn forget_leaving_page(&mut self) {
        if let Some(change) = &mut self.page_change {
            change.kept = None;
        }
    }

    /// The playlist whose page was just left.
    pub(super) fn leaving_playlist(&self) -> Option<&PlaylistViewCache> {
        self.page_change.as_ref()?.kept.as_ref()?.playlist.as_ref()
    }

    fn end_page_change(&mut self) {
        if let Some(change) = self.page_change.take()
            && change.from == NavView::Stats
            && self.nav != NavView::Stats
        {
            self.drop_stats();
        }
    }

    pub(crate) fn step_page_change(&mut self, window: &Window) {
        let Some(change) = &self.page_change else {
            return;
        };
        // Once more after it's over, for what's drawn apart from the page.
        window.request_animation_frame();
        let way = &change.way;
        if change.since.elapsed() >= way.moving.max(way.fading).max(LEAVE) {
            self.end_page_change();
        }
    }

    /// How visible the open page is.
    pub(crate) fn page_opacity(&self) -> f32 {
        self.page_change.as_ref().map_or(1., |change| {
            let t = part(change.since.elapsed(), change.way.fading);
            if self.compact_layout() {
                // Without the leaving page underneath, start partially visible so
                // there is no dark flash while halving per-frame layout work.
                0.35 + 0.65 * (1. - (1. - t).powi(2))
            } else {
                t
            }
        })
    }

    /// How visible the buttons above the open page are. They stay if the page
    /// that was just left has the same.
    pub(crate) fn page_buttons_opacity(&self) -> f32 {
        match &self.page_change {
            Some(change) if lists_songs(&change.from) && lists_songs(&self.nav) => 1.,
            _ => self.page_opacity(),
        }
    }

    /// How visible the page that was just left is.
    fn leaving_page_opacity(&self) -> f32 {
        if self.compact_layout() {
            return 0.;
        }
        self.page_change.as_ref().map_or(0., |change| {
            // Mostly gone by the time there's something to read on the next.
            change.visible * (1. - part(change.since.elapsed(), LEAVE)).powi(2)
        })
    }

    fn leaving_lyrics(&self) -> bool {
        self.page_change
            .as_ref()
            .is_some_and(|change| change.from == NavView::Lyrics)
    }

    /// Lyrics are showing, or are just fading out.
    pub(crate) fn lyrics_on_screen(&self) -> bool {
        self.lyrics_showing() || self.leaving_lyrics()
    }

    /// How visible the lyrics' background is.
    pub(crate) fn backdrop_opacity(&self) -> f32 {
        if self.full_view.shown() {
            1.
        } else if self.nav == NavView::Lyrics {
            self.page_opacity()
        } else {
            self.leaving_page_opacity()
        }
    }

    /// The colors to draw at the top, and how visible each is.
    pub(crate) fn page_washes(&self) -> Vec<(Wash, f32)> {
        let to = self.page_wash();
        let from = self.page_change.as_ref().and_then(|change| change.wash);
        // It's already there under the one that fades out, but the lyrics'
        // background is behind it.
        let to_opacity = if self.leaving_lyrics() {
            self.page_opacity()
        } else {
            1.
        };
        let from_opacity = self.leaving_page_opacity();
        to.map(|wash| (wash, to_opacity))
            .into_iter()
            .chain(
                from.filter(|_| from != to && from_opacity > 0.)
                    .map(|wash| (wash, from_opacity)),
            )
            .collect()
    }

    /// The page that was just left, to go under the open one.
    pub(crate) fn render_leaving_page(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let opacity = self.leaving_page_opacity();
        if opacity <= 0. {
            return None;
        }
        // Pages look at which one is open.
        let change = self.page_change.as_mut()?;
        let has_cover = has_cover(&change.from);
        let mut kept = change.kept.take()?;
        let open = mem::replace(&mut self.nav, change.from.clone());
        self.swap_kept(&mut kept);
        self.ensure_view_cache();
        let page = self.render_main_view(window, cx);
        self.swap_kept(&mut kept);
        self.nav = open;
        self.page_change.as_mut()?.kept = Some(kept);
        Some(
            div()
                .id("leaving-page")
                .absolute()
                .inset_0()
                .pt(px(scaled(TOPBAR_HEIGHT)))
                // Like the open page.
                .when(has_cover, gpui::Styled::overflow_hidden)
                .flex()
                .flex_col()
                .opacity(opacity)
                .child(page)
                .into_any_element(),
        )
    }

    /// The open page, wherever it is on its way in.
    pub(crate) fn render_open_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.render_main_view(window, cx);
        let has_cover = has_cover(&self.nav);
        if self.page_change.is_none() && !has_cover {
            return page;
        }
        let dpr = self.scale_factor.max(1.);
        let snap = |v: f32| (v * dpr).round() / dpr;
        let (across, down) = self.page_change.as_ref().map_or((0., 0.), |change| {
            let left = left_to_go(
                change.since.elapsed(),
                change.way.moving,
                self.compact_layout(),
            );
            let (across, down) = change.way.from;
            (snap(scaled(across) * left), snap(scaled(down) * left))
        });
        let bar = px(scaled(TOPBAR_HEIGHT));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // It would be over the bars above and below.
            .when(
                has_cover || (across, down) != (0., 0.),
                gpui::Styled::overflow_hidden,
            )
            // The cover's shadow goes behind the one above, moving or not, but
            // not over the sidebar.
            .when(has_cover, |d| d.mt(-bar).pt(bar))
            .child(
                div()
                    .relative()
                    .left(px(across))
                    .top(px(down))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .opacity(self.page_opacity())
                    .child(page),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_settle_in_their_place() {
        let time = Duration::from_millis(320);
        let at = |ms| left_to_go(Duration::from_millis(ms), time, false);
        assert_eq!((at(0), at(320), at(5000)), (1., 0., 0.));
        // Most of the way is in the first half.
        assert!(at(160) < 0.1);
        assert_eq!(left_to_go(Duration::ZERO, Duration::ZERO, false), 0.);
        assert_eq!(part(Duration::from_secs(9), time), 1.);
    }

    #[test]
    fn pages_come_from_where_they_are() {
        let from =
            |a: &NavView, b: &NavView, back| Way::between(a, b, back, false).map(|way| way.from);
        let (songs, albums, stats) = (NavView::Songs, NavView::Albums, NavView::Stats);
        let artist = NavView::ArtistDetail("a".into());
        let [first, second] = [NavView::Playlist(0), NavView::Playlist(1)];
        // Further down or up the sidebar.
        for (a, b) in [(&songs, &albums), (&stats, &first), (&first, &second)] {
            assert_eq!(from(a, b, false), Some((0., 24.)));
            assert_eq!(from(b, a, false), Some((0., -24.)));
        }
        // Into an artist and out again.
        assert_eq!(from(&songs, &artist, false), Some((32., 0.)));
        assert_eq!(from(&artist, &songs, true), Some((-32., 0.)));
        assert_eq!(from(&artist, &NavView::Artists, false), Some((-32., 0.)));
        assert_eq!(from(&artist, &stats, false), Some((0., 24.)));
        // The lists of the History page have their tabs in common.
        let history = NavView::History;
        assert_eq!(
            from(
                &history(HistoryList::Recent),
                &history(HistoryList::MostPlayed),
                false
            ),
            None
        );
    }
}
