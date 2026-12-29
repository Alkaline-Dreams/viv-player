//! A cover in front of everything else, as large as fits. The wheel, two fingers or
//! a double click zoom in, and it can be dragged around then.

use std::{
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Context, Image, MouseButton, MouseDownEvent, ObjectFit, PinchEvent, Pixels, Point,
    ScrollEvent, ScrollSource, TouchPhase, Window, div, prelude::*, px, rgb,
};

use crate::{
    app::{MusicPlayer, state::SliderKind},
    library::{AlbumKey, PlaylistCoverMode, UserPlaylist},
    tags::metadata::{self, CoverSource, WholeCover},
    theme::{CORNER, PANEL, scaled},
    ui::{
        controls::close_btn,
        crop_editor::preview_for,
        decoded_images::large_art,
        dialogs::Dialog,
        playlist_cover::{grid_cells, render_playlist_cover_box},
        widgets::touch_grip,
    },
};

const MOST_ZOOM: f32 = 6.;
/// How far a double click zooms in.
const CLOSER: f32 = 2.5;
/// How much a pixel of wheel movement zooms.
const WHEEL_ZOOM: f32 = 0.004;
/// A press that moves less than this is a click.
const STILL: f32 = 6.;
/// How soon and how near the second click of a double click has to be.
const TWICE_WITHIN: Duration = Duration::from_millis(350);
const TWICE_NEAR: f32 = 40.;
/// Most of the way to where it's going takes this long.
const GLIDE: f32 = 0.055;

/// Whose cover to show.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CoverOf {
    Album(AlbumKey),
    /// By [`crate::library::artist_key_for`].
    Artist(String),
    Playlist(usize),
}

/// How a cover is shown: how much larger than it fits, and how far its middle is
/// from the middle of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    zoom: f32,
    x: f32,
    y: f32,
}

impl View {
    const WHOLE: Self = Self {
        zoom: 1.,
        x: 0.,
        y: 0.,
    };

    /// Zoomed by this much, while what's at `at`, from the middle of the window,
    /// stays there.
    fn zoomed(self, by: f32, at: (f32, f32)) -> Self {
        let zoom = (self.zoom * by).clamp(1., MOST_ZOOM);
        let by = zoom / self.zoom;
        Self {
            zoom,
            x: at.0 - (at.0 - self.x) * by,
            y: at.1 - (at.1 - self.y) * by,
        }
    }

    fn moved(self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            ..self
        }
    }

    /// With no more empty space beside a cover that is `size` in full than there
    /// has to be in this much `room`.
    fn within(self, size: (f32, f32), room: (f32, f32)) -> Self {
        let keep = |at: f32, size: f32, room: f32| {
            let most = ((size * self.zoom - room) / 2.).max(0.);
            at.clamp(-most, most)
        };
        Self {
            zoom: self.zoom,
            x: keep(self.x, size.0, room.0),
            y: keep(self.y, size.1, room.1),
        }
    }

    /// This much of the way from here to `to`.
    fn toward(self, to: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            zoom: mix(self.zoom, to.zoom),
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
        }
    }

    fn close_to(self, other: Self) -> bool {
        (self.zoom - other.zoom).abs() < 0.001
            && (self.x - other.x).abs() < 0.3
            && (self.y - other.y).abs() < 0.3
    }

    /// Whether `at`, from the middle of the window, is on a cover of this size.
    fn covers(self, size: (f32, f32), at: (f32, f32)) -> bool {
        (at.0 - self.x).abs() <= size.0 * self.zoom / 2.
            && (at.1 - self.y).abs() <= size.1 * self.zoom / 2.
    }
}

/// How large something of this shape is if it just fits in `room`.
fn fitted((width, height): (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let scale = (room.0 / width).min(room.1 / height);
    (width * scale, height * scale)
}

/// The mouse button or finger that's down.
struct Press {
    from: Point<Pixels>,
    view: View,
    moved: bool,
}

/// What's there until the cover is loaded in full, or if that fails.
enum Face {
    Cover(Arc<Image>),
    Playlist {
        playlist: Box<UserPlaylist>,
        grid: Vec<Arc<Image>>,
        picture: Option<Arc<Image>>,
    },
}

pub(crate) struct CoverViewer {
    face: Face,
    whole: Option<WholeCover>,
    /// Shared with what loads it, if it's still loading.
    loading: Option<Rc<()>>,
    shown: View,
    /// Where that's on its way to.
    target: View,
    last_frame: Option<Instant>,
    press: Option<Press>,
    /// The middle between two fingers.
    pinch: Option<Point<Pixels>>,
    clicked: Option<(Instant, Point<Pixels>)>,
}

impl CoverViewer {
    pub(super) fn loading(&self) -> bool {
        self.loading.is_some()
    }

    fn hold(&mut self, view: View) {
        self.shown = view;
        self.target = view;
    }

    /// Whether this is the second click of a double click.
    fn click(&mut self, at: Point<Pixels>, now: Instant) -> bool {
        let twice = self.clicked.take().is_some_and(|(before, there)| {
            let by = at - there;
            now.duration_since(before) <= TWICE_WITHIN
                && f32::from(by.x).hypot(f32::from(by.y)) <= TWICE_NEAR
        });
        if !twice {
            self.clicked = Some((now, at));
        }
        twice
    }
}

impl MusicPlayer {
    /// One of these songs whose cover this is.
    fn song_with_cover<'a>(
        &'a self,
        songs: impl Iterator<Item = &'a usize> + Clone,
        cover: &Arc<Image>,
    ) -> Option<PathBuf> {
        let mut tracks = songs.clone().map(|&ix| &self.library_tracks[ix]);
        let has_it = tracks.find(|t| t.thumb.as_ref().is_some_and(|thumb| thumb.id == cover.id));
        let track = has_it.or_else(|| songs.clone().next().map(|&ix| &self.library_tracks[ix]))?;
        Some(track.path.clone())
    }

    /// What to show of a cover right away, and where all of it is.
    fn find_cover(&self, of: &CoverOf) -> Option<(Face, Option<CoverSource>)> {
        match of {
            CoverOf::Album(key) => {
                let album = self.view_cache.album(key)?;
                let thumb = album.thumb.clone()?;
                let song = self.song_with_cover(album.track_indices.iter(), &thumb);
                Some((Face::Cover(thumb), song.map(CoverSource::Song)))
            }
            CoverOf::Artist(key) => {
                let artist = self.view_cache.artist(key)?;
                let picture = self.artist_picture(artist)?;
                let chosen = self.library_store.artist_pictures.get(key);
                let source = match chosen.filter(|cover| self.custom_covers.contains_key(cover)) {
                    Some(chosen) => Some(CoverSource::Chosen(chosen.clone())),
                    None => self
                        .song_with_cover(artist.track_indices.iter(), &picture)
                        .map(CoverSource::Song),
                };
                Some((Face::Cover(picture), source))
            }
            CoverOf::Playlist(ix) => {
                let playlist = self.library_store.playlists.get(*ix)?;
                let grid = self.view_cache.playlist_grid_thumbs.get(*ix);
                let grid = grid.cloned().unwrap_or_default();
                let chosen = playlist.custom_cover();
                let picture = chosen
                    .as_ref()
                    .and_then(|cover| self.custom_covers.get(cover).cloned());
                let song = |cover: &Arc<Image>| {
                    let songs: Vec<usize> = playlist
                        .tracks
                        .iter()
                        .filter_map(|path| self.library_by_path.get(path).copied())
                        .collect();
                    self.song_with_cover(songs.iter(), cover)
                };
                let source = match &playlist.cover_mode {
                    PlaylistCoverMode::Icon => None,
                    PlaylistCoverMode::Image(_) => chosen
                        .filter(|_| picture.is_some())
                        .map(CoverSource::Chosen),
                    PlaylistCoverMode::Grid => match &*grid {
                        [] => None,
                        [only] => song(only).map(CoverSource::Song),
                        _ => {
                            let songs = grid_cells(&grid).into_iter().map(song);
                            songs.collect::<Option<_>>().map(CoverSource::Collage)
                        }
                    },
                };
                let face = Face::Playlist {
                    playlist: Box::new(playlist.clone()),
                    grid,
                    picture,
                };
                Some((face, source))
            }
        }
    }

    pub(crate) fn view_cover(&mut self, of: &CoverOf, cx: &mut Context<Self>) {
        let Some((face, source)) = self.find_cover(of) else {
            return;
        };
        self.context_menu = None;
        let loading = source.map(|source| {
            let token = Rc::new(());
            let task = cx
                .background_executor()
                .spawn(async move { metadata::load_whole_cover(&source) });
            let mine = token.clone();
            cx.spawn(async move |this, cx| {
                let whole = task.await;
                this.update(cx, |this, cx| {
                    let viewer = this.cover_viewer.as_mut().filter(|viewer| {
                        let loading = viewer.loading.as_ref();
                        loading.is_some_and(|loading| Rc::ptr_eq(loading, &mine))
                    });
                    if let Some(viewer) = viewer {
                        viewer.loading = None;
                        viewer.whole = whole;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
            token
        });
        self.cover_viewer = Some(CoverViewer {
            face,
            whole: None,
            loading,
            shown: View::WHOLE,
            target: View::WHOLE,
            last_frame: None,
            press: None,
            pinch: None,
            clicked: None,
        });
        cx.notify();
    }

    pub(crate) fn close_cover_viewer(&mut self, cx: &mut Context<Self>) {
        if self.dismiss(Dialog::Cover) {
            cx.notify();
        }
    }

    /// How large the cover is without any zoom, and how much room there is.
    fn viewer_sizes(&self, viewer: &CoverViewer) -> ((f32, f32), (f32, f32)) {
        let room = (self.window_width, self.window_height);
        let around = if self.compact_layout() {
            12.
        } else {
            scaled(56.)
        };
        let inside = |side: f32| (side - around * 2.).max(80.);
        let shape = viewer
            .whole
            .as_ref()
            .map_or((1., 1.), |whole| (whole.size.0 as f32, whole.size.1 as f32));
        (fitted(shape, (inside(room.0), inside(room.1))), room)
    }

    /// Where something in the window is from the middle of it.
    fn off_middle(&self, at: Point<Pixels>) -> (f32, f32) {
        let insets = self.window_insets;
        (
            f32::from(at.x - insets.left) - self.window_width / 2.,
            f32::from(at.y - insets.top) - self.window_height / 2.,
        )
    }

    /// Get closer to where it's going. Called before each time the window is drawn.
    pub(super) fn step_cover_viewer(&mut self, window: &Window) {
        let Some(viewer) = &self.cover_viewer else {
            return;
        };
        let (size, room) = self.viewer_sizes(viewer);
        let Some(viewer) = &mut self.cover_viewer else {
            return;
        };
        // The window may have another size now.
        viewer.target = viewer.target.within(size, room);
        if viewer.shown.close_to(viewer.target) {
            viewer.shown = viewer.target;
            viewer.last_frame = None;
            return;
        }
        let now = Instant::now();
        let passed = viewer
            .last_frame
            .map_or(1. / 60., |last| now.duration_since(last).as_secs_f32());
        viewer.last_frame = Some(now);
        let part = 1. - (-passed / GLIDE).exp();
        viewer.shown = viewer.shown.toward(viewer.target, part);
        window.request_animation_frame();
    }

    fn grab_viewer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.cover_viewer {
            // Android may not have said that two fingers were lifted.
            viewer.pinch = None;
            viewer.press = Some(Press {
                from: at,
                view: viewer.shown,
                moved: false,
            });
            self.begin_drag(SliderKind::Viewer, at, cx);
        }
    }

    pub(crate) fn drag_viewer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(viewer) = &self.cover_viewer else {
            return;
        };
        let (size, room) = self.viewer_sizes(viewer);
        let Some(viewer) = self.cover_viewer.as_mut().filter(|v| v.pinch.is_none()) else {
            return;
        };
        let from_here = |viewer: &CoverViewer| Press {
            from: at,
            view: viewer.shown,
            moved: true,
        };
        let Some(press) = &viewer.press else {
            // The finger that's left of two.
            viewer.press = Some(from_here(viewer));
            return;
        };
        let by = at - press.from;
        let (x, y) = (f32::from(by.x), f32::from(by.y));
        if press.moved {
            let view = press.view.moved(x, y).within(size, room);
            viewer.hold(view);
            cx.notify();
        } else if x.hypot(y) >= STILL {
            viewer.press = Some(from_here(viewer));
        }
    }

    /// The touch turned out to be nothing, so it's no click either.
    pub(crate) fn let_go_of_viewer(&mut self) {
        if let Some(viewer) = &mut self.cover_viewer {
            viewer.press = None;
        }
    }

    pub(crate) fn drop_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = &self.cover_viewer else {
            return;
        };
        let (size, room) = self.viewer_sizes(viewer);
        let Some(viewer) = &mut self.cover_viewer else {
            return;
        };
        let Some(press) = viewer.press.take().filter(|press| !press.moved) else {
            return;
        };
        let shown = viewer.shown;
        let twice = viewer.click(press.from, Instant::now());
        let at = self.off_middle(press.from);
        if !shown.covers(size, at) {
            self.close_cover_viewer(cx);
            return;
        }
        let Some(viewer) = &mut self.cover_viewer else {
            return;
        };
        if twice && viewer.whole.is_some() {
            viewer.target = if viewer.target.zoom > 1.01 {
                View::WHOLE
            } else {
                viewer.target.zoomed(CLOSER, at).within(size, room)
            };
            cx.notify();
        }
    }

    fn zoom_viewer_with_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let by = f32::from(ev.delta.pixel_delta(px(16.)).y);
        let Some(viewer) = &self.cover_viewer else {
            return;
        };
        let (size, room) = self.viewer_sizes(viewer);
        let at = self.off_middle(ev.position);
        if let Some(viewer) = self.cover_viewer.as_mut().filter(|v| v.whole.is_some()) {
            let view = viewer.target.zoomed((by * WHEEL_ZOOM).exp(), at);
            viewer.target = view.within(size, room);
            // A drag goes on from here.
            viewer.press = None;
            cx.notify();
        }
    }

    fn pinch_viewer(&mut self, ev: &PinchEvent, cx: &mut Context<Self>) {
        let Some(viewer) = &self.cover_viewer else {
            return;
        };
        let (size, room) = self.viewer_sizes(viewer);
        let before = viewer.pinch.unwrap_or(ev.position);
        let at = self.off_middle(before);
        let Some(viewer) = &mut self.cover_viewer else {
            return;
        };
        viewer.press = None;
        if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            viewer.pinch = None;
            return;
        }
        viewer.pinch = Some(ev.position);
        if viewer.whole.is_some() {
            let by = ev.position - before;
            let view = viewer
                .shown
                .zoomed((1. + ev.delta).max(0.1), at)
                .moved(f32::from(by.x), f32::from(by.y));
            viewer.hold(view.within(size, room));
            cx.notify();
        }
    }

    pub(crate) fn render_cover_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewer = self.cover_viewer.as_ref()?;
        let ((width, height), room) = self.viewer_sizes(viewer);
        let View { zoom, x, y } = viewer.shown;
        let (shown_w, shown_h) = (width * zoom, height * zoom);
        let whole = viewer
            .whole
            .as_ref()
            .and_then(|whole| preview_for(&whole.previews, shown_w.max(shown_h), window, cx));
        let fill = |image: Arc<Image>| {
            large_art(image)
                .size_full()
                .rounded(px(CORNER))
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        };
        let picture = match (whole, &viewer.face) {
            (Some(whole), _) => fill(whole),
            (None, Face::Cover(cover)) => fill(cover.clone()),
            (
                None,
                Face::Playlist {
                    playlist,
                    grid,
                    picture,
                },
            ) => {
                let side = shown_w.min(shown_h);
                render_playlist_cover_box(playlist, grid, picture.clone(), side).into_any_element()
            }
        };
        let dragging = self.dragging == Some(SliderKind::Viewer);
        let stage = div()
            .id("cover-viewer")
            .size_full()
            .map(|d| match (viewer.target.zoom > 1.01, dragging) {
                (true, true) => d.cursor_grabbing(),
                (true, false) => d.cursor_grab(),
                (false, _) => d.cursor_default(),
            })
            .child(
                div()
                    .absolute()
                    .left(px(room.0 / 2. + x - shown_w / 2.))
                    .top(px(room.1 / 2. + y - shown_h / 2.))
                    .w(px(shown_w))
                    .h(px(shown_h))
                    .child(picture),
            )
            .child(touch_grip(0., Self::grab_viewer, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.grab_viewer(ev.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if ev.source != ScrollSource::Touch {
                    this.zoom_viewer_with_wheel(ev, cx);
                }
                cx.stop_propagation();
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                this.pinch_viewer(ev, cx);
                cx.stop_propagation();
            }))
            .child(
                close_btn("cover-viewer-close", 36.)
                    .occlude()
                    .absolute()
                    .top(px(scaled(10.)))
                    .right(px(scaled(10.)))
                    .bg(rgb(PANEL))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.close_cover_viewer(cx))),
            );
        let backdrop = div()
            .id("cover-viewer-backdrop")
            .occlude()
            .absolute()
            .inset_0();
        Some(self.place_dialog(Dialog::Cover, backdrop, stage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (400., 400.);
    const ROOM: (f32, f32) = (420., 900.);

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let view = View {
            zoom: 2.,
            x: 30.,
            y: -10.,
        };
        let at = (100., 60.);
        let closer = view.zoomed(1.5, at);
        // The same spot of the cover, in its own size.
        let spot = |v: View| ((at.0 - v.x) / v.zoom, (at.1 - v.y) / v.zoom);
        let (before, after) = (spot(view), spot(closer));
        assert!(near(before.0, after.0) && near(before.1, after.1));
        assert_eq!(closer.zoom, 3.);
    }

    #[test]
    fn zoom_has_its_limits() {
        assert_eq!(View::WHOLE.zoomed(100., (0., 0.)).zoom, MOST_ZOOM);
        let zoomed = View::WHOLE.zoomed(3., (90., 90.));
        assert_eq!(
            zoomed.zoomed(0.01, (5., 5.)).within(SIZE, ROOM),
            View::WHOLE
        );
    }

    #[test]
    fn it_cannot_be_dragged_away() {
        // As large as it fits, it stays in the middle.
        assert_eq!(View::WHOLE.moved(50., 50.).within(SIZE, ROOM), View::WHOLE);
        let view = View::WHOLE.zoomed(2., (0., 0.)).moved(999., 999.);
        let view = view.within(SIZE, ROOM);
        // 800 wide in 420, but still less high than there's room for.
        assert_eq!((view.x, view.y), (190., 0.));
    }

    #[test]
    fn covers_fit_whatever_their_shape() {
        assert_eq!(fitted((1000., 1000.), (400., 900.)), (400., 400.));
        assert_eq!(fitted((500., 1000.), (400., 600.)), (300., 600.));
    }

    #[test]
    fn a_click_beside_the_cover_is_not_on_it() {
        assert!(View::WHOLE.covers(SIZE, (199., -199.)));
        assert!(!View::WHOLE.covers(SIZE, (0., 210.)));
        assert!(View::WHOLE.zoomed(2., (0., 0.)).covers(SIZE, (0., 210.)));
    }
}
