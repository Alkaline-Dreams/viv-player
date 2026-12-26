//! What a finger can do with a song in a list: slide it to the right to add it to
//! the queue or to the left to add it to a playlist and, where songs can be moved,
//! hold it until it comes along and put it somewhere else.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    BoxShadow, Context, DispatchPhase, Div, HitboxBehavior, Image, LongPressEvent, PathBuilder,
    Pixels, Point, ScrollEvent, ScrollSource, SharedString, Stateful, TouchPhase,
    UniformListScrollHandle, Window, canvas, div, point, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, NavView, PlaylistDrag},
    },
    settings::palette,
    theme::{BUTTON, CORNER, MUTED, ROW_HOVER, TEXT, lerp, row_height, thumb_size, with_alpha},
    ui::{
        icons::{Icon, icon},
        page_change::part,
        widgets::thumbnail,
    },
};

/// How far a song has to be slid for something to happen.
const FAR_ENOUGH: f32 = 72.;
/// How much of the finger's way it follows from there.
const HELD_BACK: f32 = 0.25;
/// A queued song stays there for a moment, with a check mark next to it.
const CONFIRM: Duration = Duration::from_millis(280);
const SLIDE_BACK: Duration = Duration::from_millis(240);

/// A song that's put down moves to its place in this time.
const LAND: Duration = Duration::from_millis(180);
/// How quickly the others make room for it, per second.
const MAKE_ROOM: f32 = 18.;

#[derive(Default)]
pub(crate) struct SongTouch {
    slide: Option<Slide>,
    /// A song was slid and let go of. A flick goes on without the finger, which the
    /// list isn't to take for scrolling: that would close the menu that just opened.
    coasting: bool,
    held: Option<HeldSong>,
}

/// The song of a row, for when it's touched.
pub(super) struct TouchedSong {
    pub(super) ix: usize,
    pub(super) key: RowKey,
    pub(super) path: PathBuf,
    pub(super) title: SharedString,
    pub(super) artist: SharedString,
    pub(super) thumb: Option<Arc<Image>>,
    /// It can be moved to another place in the list.
    pub(super) movable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Finger {
    /// It stopped a scrolling list, and hasn't moved yet.
    Resting,
    Sliding,
    Lifted(Instant),
}

/// What a song is slid to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goal {
    /// To the right.
    Queue,
    /// To the left.
    Playlist,
}

struct Slide {
    key: RowKey,
    path: PathBuf,
    finger: Finger,
    /// How far to the right the finger went. Below zero, it's to the left.
    moved: f32,
    /// The queue's own songs are already in it, and only go to the left.
    in_queue: bool,
    queued: bool,
}

impl Slide {
    /// What happens if it's let go of here.
    fn goal(&self) -> Option<Goal> {
        if self.moved >= FAR_ENOUGH && !self.in_queue {
            Some(Goal::Queue)
        } else if self.moved <= -FAR_ENOUGH {
            Some(Goal::Playlist)
        } else {
            None
        }
    }

    /// How long ago it started to go back.
    fn going_back(&self, now: Instant) -> Duration {
        let Finger::Lifted(since) = self.finger else {
            return Duration::ZERO;
        };
        let wait = if self.queued { CONFIRM } else { Duration::ZERO };
        now.duration_since(since).saturating_sub(wait)
    }

    /// How far to the right the song is.
    fn offset(&self, now: Instant) -> f32 {
        let most = if self.in_queue { 0. } else { FAR_ENOUGH };
        let free = self.moved.clamp(-FAR_ENOUGH, most);
        let past = if self.in_queue && self.moved > 0. {
            0.
        } else {
            self.moved - free
        };
        let offset = free + past * HELD_BACK;
        offset * (1. - part(self.going_back(now), SLIDE_BACK)).powi(3)
    }
}

/// A song that was picked up. [`MusicPlayer::drag`] says where it would go.
struct HeldSong {
    /// Where that list is.
    page: NavView,
    title: SharedString,
    artist: SharedString,
    thumb: Option<Arc<Image>>,
    /// The finger is this far below the top of it.
    grab: f32,
    /// How far each song in view has moved to make room, in rows.
    room: HashMap<usize, f32>,
    stepped: Instant,
    landing: Option<Landing>,
}

/// It was put down, and is on its way to its place in the list.
#[derive(Clone, Copy)]
struct Landing {
    since: Instant,
    /// Its top, in the window.
    from: f32,
    to: usize,
}

/// The place in a list for a song whose top is `top` pixels below that of the
/// first one.
fn place_at(top: f32, row_height: f32, first: usize, len: usize) -> usize {
    let place = (top / row_height).round().max(0.) as usize;
    place.min(len.saturating_sub(1)).max(first)
}

/// Before which of the songs it goes, counting itself.
fn gap_for(place: usize, from: usize) -> usize {
    place + usize::from(place > from)
}

fn place_for(gap: usize, from: usize) -> usize {
    gap - usize::from(gap > from)
}

/// Which way the song at `ix` moves, in rows, for the one at `from` to fit in the
/// gap.
fn room_for(ix: usize, from: usize, gap: usize) -> f32 {
    if ix > from && ix < gap {
        -1.
    } else if ix >= gap && ix < from {
        1.
    } else {
        0.
    }
}

/// The songs have really moved to where they already seemed to be, so what's left
/// of their way there is that much less.
fn after_move(room: &HashMap<usize, f32>, from: usize, gap: usize) -> HashMap<usize, f32> {
    room.iter()
        .filter(|(ix, _)| **ix != from)
        .filter_map(|(&ix, &moved)| {
            let by = room_for(ix, from, gap);
            let now = ix.checked_add_signed(by as isize)?;
            Some((now, moved - by))
        })
        .collect()
}

impl SongTouch {
    /// A finger holds a song.
    pub(crate) fn holding(&self) -> bool {
        self.held.as_ref().is_some_and(|h| h.landing.is_none())
    }

    /// Whether that song is to the right of its place.
    pub(super) fn slid_right(&self, key: &RowKey) -> bool {
        let slide = self.slide.as_ref().filter(|s| s.key == *key);
        slide.is_some_and(|s| s.offset(Instant::now()).round() > 0.)
    }

    /// A song is above the list, held or not.
    pub(super) fn lifted(&self) -> bool {
        self.held.is_some()
    }
}

/// A short vibration, stronger for something that was picked up.
fn feel(strong: bool) {
    #[cfg(target_os = "android")]
    crate::android::feel(strong);
    #[cfg(not(target_os = "android"))]
    let _ = strong;
}

impl MusicPlayer {
    /// The list a song is dragged in, how many songs it has, and where the first
    /// one is in it.
    pub(crate) fn dragged_list(&self) -> (UniformListScrollHandle, usize, f32) {
        match self.nav {
            NavView::Playlist(pl_ix) => {
                let playlist = self.library_store.playlists.get(pl_ix);
                let above = if self.compact_layout() {
                    f32::from(self.songs_from.get())
                } else {
                    0.
                };
                let len = playlist.map_or(0, |p| p.tracks.len());
                (self.library_scroll.clone(), len, above)
            }
            _ => (self.playlist_scroll.clone(), self.tracks.len(), 0.),
        }
    }

    /// Where the first song of that list is in the window.
    fn dragged_list_top(&self) -> f32 {
        let (list, _, above) = self.dragged_list();
        let handle = &list.0.borrow().base_handle;
        f32::from(handle.bounds().top() + handle.offset().y) + above
    }

    /// The top of a held song, which stays in view.
    fn held_top(&self, grab: f32) -> Option<f32> {
        let drag = self.drag.as_ref()?;
        let (top, bottom) = (f32::from(drag.list.top()), f32::from(drag.list.bottom()));
        let lowest = (bottom - row_height()).max(top);
        Some((f32::from(drag.pointer.y) - grab).clamp(top, lowest))
    }

    /// Where a held song would go. None if there's none.
    pub(crate) fn held_gap(&self, first: usize) -> Option<usize> {
        let held = self.song_touch.held.as_ref()?;
        let from = self.drag.as_ref()?.from;
        let top = self.held_top(held.grab)? - self.dragged_list_top();
        let (_, len, _) = self.dragged_list();
        Some(gap_for(place_at(top, row_height(), first, len), from))
    }

    /// Returns whether it's held now.
    fn pick_up(&mut self, song: &TouchedSong, row_top: Pixels, at: Point<Pixels>) -> bool {
        let playing = self.nav == NavView::Queue && self.current == Some(song.ix);
        if playing || self.drag.is_some() || self.dragging.is_some() {
            return false;
        }
        let (list, ..) = self.dragged_list();
        let bounds = list.0.borrow().base_handle.bounds();
        self.context_menu = None;
        self.song_touch.slide = None;
        self.drag = Some(PlaylistDrag {
            from: song.ix,
            many: false,
            gap: Some(song.ix),
            pointer: at,
            list: bounds,
            last_frame: None,
        });
        self.song_touch.held = Some(HeldSong {
            page: self.nav.clone(),
            title: song.title.clone(),
            artist: song.artist.clone(),
            thumb: song.thumb.clone(),
            grab: f32::from(at.y - row_top),
            room: HashMap::new(),
            stepped: Instant::now(),
            landing: None,
        });
        feel(true);
        true
    }

    /// The finger holding a song moved, or let go of it.
    pub(super) fn hold_song(&mut self, ev: &LongPressEvent, cx: &mut Context<Self>) {
        if !self.song_touch.holding() {
            return;
        }
        match ev.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                if let Some(drag) = &mut self.drag {
                    drag.pointer = ev.position;
                }
                let (list, len, _) = self.dragged_list();
                self.update_drop_gap_for(len, &list);
            }
            TouchPhase::Ended => self.put_down(true, cx),
            TouchPhase::Cancelled => self.put_down(false, cx),
        }
        cx.notify();
    }

    fn put_down(&mut self, there: bool, cx: &mut Context<Self>) {
        let Some(mut held) = self.song_touch.held.take() else {
            return;
        };
        let top = self.held_top(held.grab);
        let (Some(top), Some(drag)) = (top, self.drag.take()) else {
            return;
        };
        let from = drag.from;
        let gap = drag.gap.filter(|_| there).unwrap_or(from);
        if there {
            match held.page {
                NavView::Playlist(pl_ix) => {
                    self.move_user_playlist_tracks(pl_ix, &[from], gap, cx);
                }
                _ => self.move_tracks(&[from], gap, cx),
            }
            held.room = after_move(&held.room, from, gap);
        }
        held.landing = Some(Landing {
            since: Instant::now(),
            from: top,
            to: place_for(gap, from),
        });
        self.song_touch.held = Some(held);
    }

    /// Called before each time the window is drawn.
    pub(super) fn step_song_touch(&mut self, window: &mut Window) {
        let now = Instant::now();
        if let Some(slide) = &self.song_touch.slide
            && matches!(slide.finger, Finger::Lifted(_))
        {
            if slide.going_back(now) >= SLIDE_BACK {
                self.song_touch.slide = None;
            } else {
                window.request_animation_frame();
            }
        }
        let Some(mut held) = self.song_touch.held.take() else {
            return;
        };
        let here = held.page == self.nav && !self.full_view.open;
        let landed = held
            .landing
            .is_some_and(|l| now.duration_since(l.since) >= LAND);
        if !here || landed || (held.landing.is_none() && self.drag.is_none()) {
            if held.landing.is_none() {
                self.drag = None;
            }
            return;
        }
        let passed = now.duration_since(held.stepped).as_secs_f32().min(0.05);
        held.stepped = now;
        let (list, len, _) = self.dragged_list();
        let list = list.0.borrow().base_handle.bounds();
        let first = (f32::from(list.top()) - self.dragged_list_top()) / row_height();
        let rows = (f32::from(list.size.height) / row_height()).ceil() as usize + 2;
        let first = first.floor().max(0.) as usize;
        let mut moving = held.landing.is_some();
        held.room = (first..len.min(first + rows))
            .map(|ix| {
                let to = self
                    .drag
                    .as_ref()
                    .and_then(|d| Some(room_for(ix, d.from, d.gap?)))
                    .unwrap_or(0.);
                let Some(&at) = held.room.get(&ix) else {
                    // Just scrolled into view.
                    return (ix, to);
                };
                let at = to + (at - to) * (-MAKE_ROOM * passed).exp();
                if (at - to).abs() < 0.005 {
                    return (ix, to);
                }
                moving = true;
                (ix, at)
            })
            .collect();
        self.song_touch.held = Some(held);
        if moving {
            window.request_animation_frame();
        }
    }

    fn start_slide(&mut self, song: &TouchedSong, by: Point<Pixels>, cx: &mut Context<Self>) {
        if by.y != px(0.) || self.song_touch.lifted() {
            return;
        }
        let finger = if by.x == px(0.) {
            Finger::Resting
        } else {
            Finger::Sliding
        };
        self.close_context_menu(cx);
        self.song_touch.slide = Some(Slide {
            key: song.key.clone(),
            path: song.path.clone(),
            finger,
            moved: f32::from(by.x),
            in_queue: self.nav == NavView::Queue,
            queued: false,
        });
        cx.notify();
    }

    /// A finger moves over the window. Returns whether that slides a song, and so
    /// nothing else.
    pub(super) fn slide_song(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        if ev.source != ScrollSource::Touch {
            return false;
        }
        if ev.touch_phase == TouchPhase::Started {
            self.song_touch.coasting = false;
        } else if self.song_touch.coasting {
            return true;
        }
        let Some(slide) = &mut self.song_touch.slide else {
            return false;
        };
        if matches!(slide.finger, Finger::Lifted(_)) {
            return false;
        }
        let by = ev.delta.pixel_delta(px(20.));
        if slide.finger == Finger::Resting {
            if by.x == px(0.) {
                // It may have moved up or down, or not at all.
                if by.y != px(0.) || ev.touch_phase != TouchPhase::Moved {
                    self.song_touch.slide = None;
                }
                return false;
            }
            slide.finger = Finger::Sliding;
        }
        let before = slide.goal();
        slide.moved += f32::from(by.x);
        let goal = slide.goal();
        let mut reached = None;
        match ev.touch_phase {
            TouchPhase::Moved => {
                if goal.is_some() && goal != before {
                    feel(false);
                }
            }
            TouchPhase::Ended => {
                slide.finger = Finger::Lifted(Instant::now());
                slide.queued = goal == Some(Goal::Queue);
                reached = goal.map(|goal| (goal, slide.path.clone()));
            }
            TouchPhase::Started | TouchPhase::Cancelled => {
                slide.finger = Finger::Lifted(Instant::now());
            }
        }
        match reached {
            Some((Goal::Queue, path)) => self.enqueue_paths(vec![path], cx),
            Some((Goal::Playlist, path)) => {
                let open_playlist = match self.nav {
                    NavView::Playlist(pl_ix) => Some(pl_ix),
                    _ => None,
                };
                let target = ContextTarget::AddToPlaylist {
                    path,
                    open_playlist,
                };
                self.open_context_menu(target, ev.position, cx);
            }
            None => {}
        }
        if matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.song_touch.coasting = true;
        }
        cx.notify();
        true
    }

    /// A `row` of a song list that can be slid and held.
    pub(super) fn touchable_row(
        &self,
        row: Stateful<Div>,
        song: TouchedSong,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let touch = &self.song_touch;
        let now = Instant::now();
        let slide = touch.slide.as_ref().filter(|s| s.key == song.key);
        let offset = slide.map_or(0., |s| s.offset(now).round());
        let behind = slide.filter(|_| offset != 0.).map(|slide| {
            let p = palette();
            let to_left = offset < 0.;
            let there = slide.queued || (slide.finger == Finger::Sliding && slide.goal().is_some());
            let (bg, color) = if there {
                (p.accent, p.on_accent)
            } else {
                (BUTTON, MUTED)
            };
            let glyph = if slide.queued {
                Icon::Check
            } else if to_left {
                Icon::Plus
            } else {
                Icon::Queue
            };
            let glyph = div()
                .absolute()
                .map(|d| if to_left { d.right_0() } else { d.left_0() })
                .top_0()
                .h_full()
                .w(px(offset.abs()))
                .overflow_hidden()
                .flex()
                .items_center()
                .when(to_left, Styled::justify_end)
                .child(
                    div()
                        .flex_none()
                        .w(px(FAR_ENOUGH))
                        .flex()
                        .justify_center()
                        .child(icon(glyph, 20., color)),
                );
            div()
                .absolute()
                .inset_0()
                .child(uncovered(offset, bg))
                .child(glyph)
        });
        let corners = px(corners(offset));

        let held = touch.held.as_ref();
        let room = held
            .and_then(|h| h.room.get(&song.ix))
            .map_or(0., |rows| (rows * row_height()).round());
        let away = held.is_some_and(|h| {
            let ix = h.landing.map(|l| l.to);
            ix.or(self.drag.as_ref().map(|d| d.from)) == Some(song.ix)
        });

        let (ix, movable) = (song.ix, song.movable);
        // A table on a phone held sideways slides itself.
        let slides = self.compact_layout();
        let song = Arc::new(song);
        let slid = song.clone();
        div()
            .id(("song-slot", ix))
            .relative()
            .w_full()
            .h(px(row_height()))
            .when(slides, |d| {
                d.on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                    if ev.source == ScrollSource::Touch && ev.touch_phase == TouchPhase::Started {
                        this.start_slide(&slid, ev.delta.pixel_delta(px(20.)), cx);
                    }
                }))
            })
            .children(behind)
            .child(
                row.when(offset > 0., |d| d.rounded_l(corners))
                    .when(offset < 0., |d| d.rounded_r(corners))
                    .left(px(offset))
                    .top(px(room))
                    .when(away, |d| d.opacity(0.)),
            )
            .when(movable, |d| d.child(hold_grip(song, cx)))
    }

    /// The song that's held, over the list.
    pub(super) fn render_held_song(&self) -> Option<Div> {
        let held = self.song_touch.held.as_ref()?;
        let list = self.dragged_list().0.0.borrow().base_handle.bounds();
        let (top, landed) = match held.landing {
            None => (self.held_top(held.grab)?, 0.),
            Some(landing) => {
                let landed = part(landing.since.elapsed(), LAND);
                let to = self.dragged_list_top() + landing.to as f32 * row_height();
                let left = (1. - landed).powi(3);
                (lerp(to, landing.from, left), landed)
            }
        };
        let shadow = with_alpha(0x000000, 0.45 * (1. - landed));
        Some(
            div()
                .absolute()
                .left(list.left())
                .top(px(top.round()))
                .w(list.size.width)
                .h(px(row_height()))
                .pl_3()
                .pr_4()
                .flex()
                .items_center()
                .gap_2p5()
                .bg(with_alpha(ROW_HOVER, 1. - landed))
                .shadow(vec![
                    BoxShadow::new(px(0.), px(3.), shadow).blur_radius(px(14.)),
                ])
                .child(thumbnail(held.thumb.clone(), thumb_size()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_base()
                                .text_color(rgb(TEXT))
                                .child(held.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(held.artist.clone()),
                        ),
                ),
        )
    }
}

/// How round the corners of a song are on the side it leaves.
fn corners(offset: f32) -> f32 {
    offset.abs().min(CORNER)
}

/// The part of a row that its song has left. The song itself is see-through, so
/// this goes around its corners.
fn uncovered(offset: f32, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // To whole pixels, as the backgrounds of the rows are.
            let dpr = window.scale_factor();
            let whole = |at: Pixels| px((f32::from(at) * dpr).round() / dpr);
            let (top, bottom) = (whole(bounds.top()), whole(bounds.bottom()));
            let to_left = offset < 0.;
            let outer = whole(if to_left {
                bounds.right()
            } else {
                bounds.left()
            });
            let inner = whole(outer + px(offset));
            let round = px(corners(offset));
            let tip = if to_left {
                inner - round
            } else {
                inner + round
            };
            let radii = point(round, round);
            let mut shape = PathBuilder::fill();
            shape.move_to(point(outer, top));
            shape.line_to(point(tip, top));
            shape.arc_to(radii, px(0.), false, to_left, point(inner, top + round));
            shape.line_to(point(inner, bottom - round));
            shape.arc_to(radii, px(0.), false, to_left, point(tip, bottom));
            shape.line_to(point(outer, bottom));
            shape.close();
            if let Ok(shape) = shape.build() {
                window.paint_path(shape, rgb(color));
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Lets a finger that rests on a row pick up its song.
fn hold_grip(song: Arc<TouchedSong>, cx: &mut Context<MusicPlayer>) -> impl IntoElement + use<> {
    let player = cx.weak_entity();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || ev.phase != TouchPhase::Started
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let held = player.update(cx, |this, cx| {
                    cx.notify();
                    this.pick_up(&song, hitbox.bounds.top(), ev.position)
                });
                if held.unwrap_or(false) {
                    // Which claims the touch.
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(moved: f32, finger: Finger, queued: bool) -> Slide {
        Slide {
            key: RowKey::PlaylistRow(0),
            path: "song.mp3".into(),
            finger,
            moved,
            in_queue: false,
            queued,
        }
    }

    #[test]
    fn a_slid_song_follows_the_finger_then_holds_back() {
        let now = Instant::now();
        let at = |moved| slide(moved, Finger::Sliding, false).offset(now);
        assert_eq!((at(-40.), at(0.), at(50.)), (-40., 0., 50.));
        for side in [-1., 1.] {
            assert_eq!(at(side * FAR_ENOUGH), side * FAR_ENOUGH);
            let further = FAR_ENOUGH + 100. * HELD_BACK;
            assert_eq!(at(side * (FAR_ENOUGH + 100.)), side * further);
        }
    }

    #[test]
    fn each_side_has_its_goal() {
        let mut song = slide(FAR_ENOUGH, Finger::Sliding, false);
        assert_eq!(song.goal(), Some(Goal::Queue));
        // A song of the queue doesn't go that way.
        song.in_queue = true;
        assert_eq!((song.goal(), song.offset(Instant::now())), (None, 0.));
        song.moved = -FAR_ENOUGH;
        assert_eq!(song.goal(), Some(Goal::Playlist));
        song.moved = 1. - FAR_ENOUGH;
        assert_eq!(song.goal(), None);
    }

    #[test]
    fn a_queued_song_waits_before_it_slides_back() {
        let start = Instant::now();
        let queued = slide(FAR_ENOUGH, Finger::Lifted(start), true);
        assert_eq!(queued.offset(start + CONFIRM), FAR_ENOUGH);
        assert_eq!(queued.offset(start + CONFIRM + SLIDE_BACK), 0.);
        let not = slide(40., Finger::Lifted(start), false);
        assert!(not.offset(start + SLIDE_BACK / 2) < 20.);
        assert_eq!(not.offset(start + SLIDE_BACK), 0.);
    }

    #[test]
    fn a_held_song_takes_the_place_it_covers_most_of() {
        assert_eq!(place_at(-30., 50., 0, 4), 0);
        assert_eq!(place_at(74., 50., 0, 4), 1);
        assert_eq!(place_at(76., 50., 0, 4), 2);
        assert_eq!(place_at(900., 50., 0, 4), 3);
        // Not above the playing song.
        assert_eq!(place_at(0., 50., 1, 4), 1);
        for from in 0..4 {
            for place in 0..4 {
                assert_eq!(place_for(gap_for(place, from), from), place);
            }
        }
    }

    #[test]
    fn the_others_make_room() {
        let room = |from, gap| (0..5).map(|ix| room_for(ix, from, gap)).collect::<Vec<_>>();
        assert_eq!(room(1, 4), [0., 0., -1., -1., 0.]);
        assert_eq!(room(3, 1), [0., 1., 1., 0., 0.]);
        assert_eq!(room(2, 2), [0.; 5]);
        assert_eq!(room(2, 3), [0.; 5]);
    }

    #[test]
    fn nothing_jumps_when_the_song_is_put_down() {
        // The last one is still on its way.
        let room = HashMap::from([(0, 0.), (1, 0.), (2, -1.), (3, -0.4)]);
        let after = after_move(&room, 1, 4);
        assert_eq!(after.len(), 3);
        for (before, now) in [(0, 0), (2, 1), (3, 2)] {
            let seemed = before as f32 + room[&before];
            assert!((now as f32 + after[&now] - seemed).abs() < 1e-6);
        }
    }
}
