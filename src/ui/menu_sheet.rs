//! The menu of a song or playlist on a phone. It comes up from the bottom of the
//! screen, and a finger can pull it back down.
//!
//! [`MusicPlayer::context_menu`] says whether it's open. This follows that, and
//! keeps what it was for until it's gone.

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Instant};

use gpui::{
    AnyElement, Context, Div, Image, MouseButton, Pixels, ScrollEvent, ScrollHandle, ScrollSource,
    SharedString, Stateful, TouchPhase, Window, canvas, deferred, div, prelude::*, px, rgb,
};

use crate::{
    app::{MusicPlayer, state::ContextTarget},
    files::file_title,
    format::format_count,
    library::{UNKNOWN_ARTIST, UserPlaylist},
    theme::{LINE_ALPHA, MUTED, PANEL, TEXT, with_alpha},
    ui::{
        cover_swipe::{FLICK, FLICK_AT_LEAST, FingerSpeed},
        player_slide::Slide,
        playlist_cover::render_playlist_cover_box,
        widgets::thumbnail,
    },
};

/// How dark the rest of the screen gets.
const DIM: f32 = 0.55;
/// The most of the screen it takes up. The rest of a longer one scrolls.
const TALLEST: f32 = 0.72;
const CORNERS: f32 = 14.;
const PICTURE: f32 = 44.;
/// How much of it has to be pulled down to close it.
const FAR_ENOUGH: f32 = 0.3;

/// What the menu is for, which is at its top.
enum Subject {
    Song {
        path: PathBuf,
        title: SharedString,
        artist: SharedString,
        thumb: Option<Arc<Image>>,
    },
    /// An album or artist.
    Songs {
        title: SharedString,
        line: SharedString,
        thumb: Option<Arc<Image>>,
    },
    Playlist {
        playlist: UserPlaylist,
        grid: Vec<Arc<Image>>,
        picture: Option<Arc<Image>>,
    },
}

/// A finger that pulls it down.
struct Pull {
    /// How far down it is.
    down: f32,
    speed: FingerSpeed,
}

pub(crate) struct MenuSheet {
    target: ContextTarget,
    subject: Option<Subject>,
    /// On its way up or down, or held by a finger.
    slide: Option<Slide>,
    closing: bool,
    height: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    touched: bool,
    pull: Option<Pull>,
}

/// Whether something that's let go of this far down, and moving down this quickly,
/// closes. At rest, it does from `far_enough` on.
pub(super) fn goes_down(down: f32, far_enough: f32, speed: f32) -> bool {
    if speed.abs() >= FLICK && down >= FLICK_AT_LEAST {
        speed > 0.
    } else {
        down >= far_enough
    }
}

impl MenuSheet {
    fn risen(&self, now: Instant) -> f32 {
        self.slide.as_ref().map_or(1., |slide| slide.risen(now))
    }

    fn close(&mut self) {
        if !self.closing {
            self.closing = true;
            self.slide = Some(Slide::new(false, self.risen(Instant::now())));
        }
    }

    pub(super) fn target(&self) -> &ContextTarget {
        &self.target
    }

    /// The song it's for. The queue may not have it anymore while this closes.
    pub(super) fn song(&self) -> Option<&PathBuf> {
        match self.subject.as_ref()? {
            Subject::Song { path, .. } => Some(path),
            Subject::Songs { .. } | Subject::Playlist { .. } => None,
        }
    }

    /// Returns whether the menu is to close, or none if it's not being pulled.
    fn moved(&mut self, by: f32, phase: TouchPhase, now: Instant) -> Option<bool> {
        let started = phase == TouchPhase::Started;
        self.touched = started || (self.touched && phase == TouchPhase::Moved);
        if self.closing {
            return None;
        }
        if self.pull.is_none() {
            let at_top = self.scroll.offset().y >= px(0.);
            // It goes on scrolling after a flick, without a finger.
            if by <= 0. || !at_top || !self.touched {
                return None;
            }
            let height = f32::from(self.height.get());
            let down = height * (1. - self.risen(now));
            self.pull = Some(Pull {
                down,
                speed: FingerSpeed::new(down, now),
            });
        }
        let pull = self.pull.as_mut()?;
        pull.down = (pull.down + by).max(0.);
        let height = f32::from(self.height.get()).max(1.);
        let held = Slide::held_at(1. - (pull.down / height).min(1.));
        if phase == TouchPhase::Moved || started {
            pull.speed.moved_to(pull.down, now);
            self.slide = Some(held);
            return Some(false);
        }
        let speed = pull.speed.at_release(now);
        let closes = phase == TouchPhase::Ended && goes_down(pull.down, height * FAR_ENOUGH, speed);
        self.slide = Some(held.let_go(!closes, -speed / height, now));
        self.closing = closes;
        self.pull = None;
        Some(closes)
    }
}

impl MusicPlayer {
    fn menu_subject(&self, target: &ContextTarget) -> Option<Subject> {
        let path = match target {
            ContextTarget::Selected => return None,
            ContextTarget::Album(key) => {
                let album = self.view_cache.album(key)?;
                return Some(Subject::Songs {
                    title: album.title.clone(),
                    line: album.artist.clone(),
                    thumb: album.thumb.clone(),
                });
            }
            ContextTarget::Artist(key) => {
                let artist = self.view_cache.artist(key)?;
                return Some(Subject::Songs {
                    title: artist.name.clone(),
                    line: format_count(artist.track_indices.len(), "song").into(),
                    thumb: self.artist_picture(artist),
                });
            }
            ContextTarget::SidebarPlaylist(ix) => {
                let playlist = self.library_store.playlists.get(*ix)?.clone();
                let grid = self.view_cache.playlist_grid_thumbs.get(*ix);
                let picture = playlist.custom_cover();
                return Some(Subject::Playlist {
                    grid: grid.cloned().unwrap_or_default(),
                    picture: picture.and_then(|cover| self.custom_covers.get(&cover).cloned()),
                    playlist,
                });
            }
            ContextTarget::Queue(id) => {
                let track = self.tracks.iter().find(|t| t.id == *id)?;
                track.path.clone()
            }
            ContextTarget::Library { path, .. }
            | ContextTarget::AddToPlaylist { path, .. }
            | ContextTarget::Playing(path) => path.clone(),
        };
        let in_library = self.library_by_path.get(&path);
        let in_queue = || self.tracks.iter().find(|t| t.path == path);
        let (title, artist, thumb) = if let Some(&ix) = in_library {
            let track = &self.library_tracks[ix];
            (
                track.title.clone(),
                track.artist.clone(),
                track.thumb.clone(),
            )
        } else if let Some(track) = in_queue() {
            (
                track.title.clone(),
                track.artist.clone(),
                track.thumb.clone(),
            )
        } else {
            (file_title(&path).into(), None, None)
        };
        Some(Subject::Song {
            path,
            title,
            artist: artist.unwrap_or_else(|| UNKNOWN_ARTIST.into()),
            thumb,
        })
    }

    /// Follow whether a menu is open. Called before each time the window is drawn.
    pub(super) fn step_menu_sheet(&mut self, window: &Window) {
        if !self.compact_layout() {
            self.menu_sheet = None;
            return;
        }
        let now = Instant::now();
        // The song may have finished and left the queue.
        if let Some(menu) = &self.context_menu
            && let ContextTarget::Queue(id) = menu.target
            && self.tracks.iter().all(|t| t.id != id)
        {
            self.context_menu = None;
        }
        if let Some(menu) = &self.context_menu {
            let known = self.menu_sheet.as_ref();
            if known.is_none_or(|sheet| sheet.closing || sheet.target != menu.target) {
                let from = known.map_or(0., |sheet| sheet.risen(now));
                self.menu_sheet = Some(MenuSheet {
                    target: menu.target.clone(),
                    subject: self.menu_subject(&menu.target),
                    slide: Some(Slide::new(true, from)),
                    closing: false,
                    height: Rc::default(),
                    scroll: ScrollHandle::new(),
                    touched: false,
                    pull: None,
                });
            }
        } else if let Some(sheet) = &mut self.menu_sheet {
            sheet.close();
        }
        let Some(sheet) = &mut self.menu_sheet else {
            return;
        };
        let Some(slide) = &mut sheet.slide else {
            return;
        };
        if sheet.pull.is_some() {
            slide.step(now);
        } else if slide.step(now) {
            window.request_animation_frame();
        } else if sheet.closing {
            self.menu_sheet = None;
        } else {
            sheet.slide = None;
        }
    }

    /// A finger moves over the window. Returns whether that pulls the menu, and so
    /// nothing else.
    pub(super) fn pull_menu(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let Some(sheet) = &mut self.menu_sheet else {
            return false;
        };
        if ev.source != ScrollSource::Touch {
            return false;
        }
        let by = f32::from(ev.delta.pixel_delta(px(20.)).y);
        let Some(closes) = sheet.moved(by, ev.touch_phase, Instant::now()) else {
            return false;
        };
        if closes {
            self.context_menu = None;
        }
        cx.notify();
        true
    }

    /// Put a menu's rows on the sheet, wherever that is on its way up or down.
    pub(super) fn place_menu_sheet(
        &self,
        sheet: &MenuSheet,
        rows: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let risen = sheet.risen(Instant::now());
        let height = sheet.height.get();
        // Out of sight until it's known how high it is.
        let known = if height > px(0.) {
            f32::from(height)
        } else {
            self.window_height
        };
        let dpr = self.scale_factor.max(1.);
        let down = ((1. - risen) * known * dpr).round() / dpr;
        let note = sheet.height.clone();
        let handle = div().flex_none().py_2().flex().justify_center().child(
            div()
                .w(px(36.))
                .h(px(4.))
                .rounded_full()
                .bg(with_alpha(TEXT, 0.25)),
        );
        let card = div()
            .id("menu-sheet")
            .relative()
            .top(px(down))
            .w_full()
            .max_h(px(self.window_height * TALLEST))
            // Its rows may already be different ones.
            .when(sheet.closing && height > px(0.), |d| d.h(height))
            .flex()
            .flex_col()
            .rounded_t(px(CORNERS))
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                canvas(
                    move |bounds, _, _| note.set(bounds.size.height),
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(handle)
            .children(sheet.subject.as_ref().map(subject_row))
            .child(
                rows.min_h_0()
                    .pb(self.window_insets.bottom + px(8.))
                    .overflow_y_scroll()
                    .track_scroll(&sheet.scroll),
            )
            // What its buttons are for may be gone.
            .when(sheet.closing, |d| {
                d.child(div().absolute().inset_0().occlude())
            });
        deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .justify_end()
                .bg(with_alpha(0x000000, DIM * risen))
                .when(!sheet.closing, |d| {
                    d.occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_context_menu(cx);
                        }),
                    )
                })
                .child(card),
        )
        .with_priority(1)
        .into_any_element()
    }
}

fn subject_row(subject: &Subject) -> Div {
    let (picture, title, line) = match subject {
        Subject::Song {
            title,
            artist,
            thumb,
            ..
        }
        | Subject::Songs {
            title,
            line: artist,
            thumb,
        } => (
            thumbnail(thumb.clone(), PICTURE),
            title.clone(),
            artist.clone(),
        ),
        Subject::Playlist {
            playlist,
            grid,
            picture,
        } => (
            render_playlist_cover_box(playlist, grid, picture.clone(), PICTURE),
            if playlist.name.is_empty() {
                "Untitled".into()
            } else {
                playlist.name.clone().into()
            },
            format_count(playlist.tracks.len(), "song").into(),
        ),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .pt_1()
        .pb_3()
        .border_b_1()
        .border_color(with_alpha(0xffffff, LINE_ALPHA))
        .child(picture)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(title))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(line),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn open() -> MenuSheet {
        MenuSheet {
            target: ContextTarget::Selected,
            subject: None,
            slide: None,
            closing: false,
            height: Rc::new(Cell::new(px(500.))),
            scroll: ScrollHandle::new(),
            touched: false,
            pull: None,
        }
    }

    #[test]
    fn it_closes_when_pulled_far_or_quickly() {
        assert!(goes_down(200., 150., 0.));
        assert!(!goes_down(100., 150., 0.));
        assert!(goes_down(60., 150., 900.));
        // Flicked back up, however far down it was.
        assert!(!goes_down(300., 150., -900.));
        assert!(!goes_down(5., 150., 900.));
    }

    #[test]
    fn a_finger_pulls_it_down_and_lets_go() {
        let (start, mut sheet) = (Instant::now(), open());
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(sheet.moved(100., TouchPhase::Started, at(0)), Some(false));
        assert_eq!(sheet.moved(150., TouchPhase::Moved, at(100)), Some(false));
        assert!((sheet.risen(at(100)) - 0.5).abs() < 0.001);
        assert_eq!(sheet.moved(0., TouchPhase::Ended, at(900)), Some(true));
        assert!(sheet.closing);
    }

    #[test]
    fn it_only_follows_a_finger_that_goes_down() {
        let (now, mut sheet) = (Instant::now(), open());
        assert_eq!(sheet.moved(-40., TouchPhase::Started, now), None);
        assert_eq!(sheet.moved(-40., TouchPhase::Ended, now), None);
        // Still scrolling by itself.
        assert_eq!(sheet.moved(40., TouchPhase::Moved, now), None);
    }
}
