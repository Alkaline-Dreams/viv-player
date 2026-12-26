//! How dialogs open and close. The window dims, and the dialog rises a little as
//! it fades in; closing is the same, only quicker and back down. When one leads
//! to another, the window stays dim in between.

use std::{
    mem,
    time::{Duration, Instant},
};

use gpui::{AnyElement, Context, Div, Stateful, Window, deferred, div, prelude::*, px, rgb};

use crate::{
    app::{MusicPlayer, state::InfoModalState},
    theme::{BG, TEXT, scaled, with_alpha},
    ui::{
        cover_viewer::CoverViewer, crop_editor::CropEditor, lyrics_editor::LyricsEditor,
        lyrics_matches::LyricsMatches, page_change::part, playlist_deletion::PlaylistDeletion,
        song_picker::SongPicker, tag_editor::TagEditor,
    },
};

/// How dark the window gets behind a dialog.
const DIM: f32 = 0.55;
/// And behind an enlarged cover.
const COVER_DIM: f32 = 0.9;
const DIMMING: Duration = Duration::from_millis(180);
/// How far below its place a dialog starts, and how long it takes to get there
/// and to fade in.
const RISE: f32 = 28.;
const RISING: Duration = Duration::from_millis(320);
const FADING: Duration = Duration::from_millis(150);
/// The same for going away.
const SINK: f32 = 10.;
const LEAVING: Duration = Duration::from_millis(130);
/// How long a dialog waits for what it's about to show, rather than opening
/// small and growing a moment later.
const PATIENCE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Dialog {
    TrackInfo,
    TagEditor,
    Crop,
    LyricsEditor,
    LyricsMatches,
    SongPicker,
    PlaylistDeletion,
    Settings,
    Credits,
    Cover,
}

const ALL: [Dialog; 10] = [
    Dialog::TrackInfo,
    Dialog::TagEditor,
    Dialog::Crop,
    Dialog::LyricsEditor,
    Dialog::LyricsMatches,
    Dialog::SongPicker,
    Dialog::PlaylistDeletion,
    Dialog::Settings,
    Dialog::Credits,
    Dialog::Cover,
];

/// What a dialog shows, or none if it isn't open.
enum Shown {
    TrackInfo(Option<InfoModalState>),
    TagEditor(Option<TagEditor>),
    Crop(Option<CropEditor>),
    LyricsEditor(Option<LyricsEditor>),
    LyricsMatches(Option<LyricsMatches>),
    SongPicker(Option<SongPicker>),
    PlaylistDeletion(Option<PlaylistDeletion>),
    Settings(bool),
    Credits(bool),
    Cover(Option<CoverViewer>),
}

/// How a dialog looks at some point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// How much of the dimming behind it there is.
    dim: f32,
    /// How visible it is.
    visible: f32,
    /// How far below its place it is (unscaled).
    down: f32,
}

impl Look {
    const SETTLED: Self = Self {
        dim: 1.,
        visible: 1.,
        down: 0.,
    };
    const GONE: Self = Self {
        dim: 0.,
        visible: 0.,
        down: RISE,
    };

    /// This far from `self` to `to`: how dim, how visible and how low.
    fn toward(self, to: Self, (dim, visible, down): (f32, f32, f32)) -> Self {
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        Self {
            dim: mix(self.dim, to.dim, dim),
            visible: mix(self.visible, to.visible, visible),
            down: mix(self.down, to.down, down),
        }
    }
}

/// Quick at first, then settling: the more so the higher `power` is.
fn eased(t: f32, power: i32) -> f32 {
    1. - (1. - t).powi(power)
}

struct Open {
    dialog: Dialog,
    from: Look,
    since: Instant,
    /// Since when it dims the window itself. Before that, the one it replaced
    /// still does, or it would go dark all at once.
    dimming: Option<Instant>,
    /// When it had something to show.
    ready: Option<Instant>,
}

impl Open {
    fn look(&self, now: Instant) -> Look {
        let risen = |time| {
            self.ready
                .map_or(0., |ready| part(now.duration_since(ready), time))
        };
        let look = self.from.toward(
            Look::SETTLED,
            (
                self.dimming
                    .map_or(0., |since| part(now.duration_since(since), DIMMING)),
                eased(risen(FADING), 2),
                eased(risen(RISING), 3),
            ),
        );
        Look {
            dim: if self.dimming.is_some() { look.dim } else { 0. },
            ..look
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.look(now) != Look::SETTLED
    }
}

struct Leaving<S> {
    dialog: Dialog,
    from: Look,
    since: Instant,
    /// Another opened in its place.
    replaced: bool,
    shown: S,
}

impl<S> Leaving<S> {
    fn look(&self, now: Instant) -> Look {
        let t = part(now.duration_since(self.since), LEAVING);
        let to = Look {
            down: self.from.down + SINK,
            ..Look::GONE
        };
        // Under the next one it stays longer, or the page would show through both.
        let faded = if self.replaced { t * t } else { eased(t, 2) };
        let undimmed = if self.replaced { 0. } else { t };
        self.from.toward(to, (undimmed, faded, t))
    }

    fn over(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= LEAVING
    }
}

/// The dialogs that are open, and those on their way out.
struct Motion<S> {
    open: Vec<Open>,
    leaving: Vec<Leaving<S>>,
}

impl<S> Motion<S> {
    /// Keep up with what's open. `is_open` tells whether a dialog is, and if so,
    /// whether it has something to show.
    fn step(&mut self, is_open: impl Fn(Dialog) -> Option<bool>, now: Instant) {
        // One that just closed as another opens hands on the dimming.
        let mut dim: f32 = 0.;
        self.open.retain(|open| {
            let still = is_open(open.dialog).is_some();
            if !still {
                dim = dim.max(open.look(now).dim);
            }
            still
        });
        for dialog in ALL {
            let Some(ready) = is_open(dialog) else {
                continue;
            };
            let open = match self.open.iter().position(|open| open.dialog == dialog) {
                Some(ix) => &mut self.open[ix],
                None => {
                    let mut from = Look { dim, ..Look::GONE };
                    if dim > 0. {
                        for leaving in &mut self.leaving {
                            leaving.replaced = true;
                        }
                    }
                    // Opened again before it was gone.
                    self.leaving.retain(|leaving| {
                        let same = leaving.dialog == dialog;
                        if same {
                            from = leaving.look(now);
                        }
                        !same
                    });
                    self.open.push(Open {
                        dialog,
                        from,
                        since: now,
                        dimming: None,
                        ready: None,
                    });
                    self.open.last_mut().expect("just added")
                }
            };
            if open.ready.is_none() && (ready || now.duration_since(open.since) >= PATIENCE) {
                open.ready = Some(now);
            }
        }
        self.leaving.retain(|leaving| !leaving.over(now));
        if !self.leaving.iter().any(|leaving| leaving.replaced) {
            for open in &mut self.open {
                open.dimming.get_or_insert(now);
            }
        }
    }

    /// `dialog` was closed, and showed this.
    fn leave(&mut self, dialog: Dialog, shown: S, now: Instant) {
        // Closed before it was ever drawn otherwise.
        if let Some(open) = self.open.iter().find(|open| open.dialog == dialog) {
            self.leaving.push(Leaving {
                dialog,
                from: open.look(now),
                since: now,
                replaced: false,
                shown,
            });
        }
    }

    fn moving(&self, now: Instant) -> bool {
        !self.leaving.is_empty() || self.open.iter().any(|open| open.moving(now))
    }
}

pub(crate) struct Dialogs {
    motion: Motion<Shown>,
    /// Set while one that's on its way out is drawn.
    drawing: Option<Look>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Self {
            motion: Motion {
                open: Vec::new(),
                leaving: Vec::new(),
            },
            drawing: None,
        }
    }
}

impl Dialogs {
    /// One that was closed is still fading out.
    pub(crate) fn leaving(&self) -> bool {
        !self.motion.leaving.is_empty()
    }

    pub(super) fn leaving_lyrics_editor(&self) -> Option<&LyricsEditor> {
        self.motion
            .leaving
            .iter()
            .find_map(|leaving| match &leaving.shown {
                Shown::LyricsEditor(ed) => ed.as_ref(),
                _ => None,
            })
    }
}

impl MusicPlayer {
    /// Whether a dialog is open, and if so, whether it has something to show.
    fn dialog_state(&self, dialog: Dialog) -> Option<bool> {
        match dialog {
            Dialog::TrackInfo => self
                .info_modal
                .as_ref()
                .map(|info| matches!(info, InfoModalState::Ready(_))),
            Dialog::TagEditor => self.tag_editor.as_ref().map(|ed| !ed.loading()),
            Dialog::Crop => self.crop_editor.as_ref().map(|_| true),
            Dialog::LyricsEditor => self.lyrics_editor.as_ref().map(|_| true),
            Dialog::LyricsMatches => self.lyrics_matches.as_ref().map(|_| true),
            Dialog::SongPicker => self.song_picker.as_ref().map(|_| true),
            Dialog::PlaylistDeletion => self.playlist_deletion.as_ref().map(|_| true),
            Dialog::Settings => self.show_settings.then_some(true),
            Dialog::Credits => self.show_credits.then_some(true),
            Dialog::Cover => self.cover_viewer.as_ref().map(|viewer| !viewer.loading()),
        }
    }

    /// Close a dialog, which then fades out. False if it wasn't open.
    pub(crate) fn dismiss(&mut self, dialog: Dialog) -> bool {
        if self.dialog_state(dialog).is_none() {
            return false;
        }
        let mut shown = match dialog {
            Dialog::TrackInfo => Shown::TrackInfo(None),
            Dialog::TagEditor => Shown::TagEditor(None),
            Dialog::Crop => Shown::Crop(None),
            Dialog::LyricsEditor => Shown::LyricsEditor(None),
            Dialog::LyricsMatches => Shown::LyricsMatches(None),
            Dialog::SongPicker => Shown::SongPicker(None),
            Dialog::PlaylistDeletion => Shown::PlaylistDeletion(None),
            Dialog::Settings => Shown::Settings(false),
            Dialog::Credits => Shown::Credits(false),
            Dialog::Cover => Shown::Cover(None),
        };
        self.swap_shown(&mut shown);
        self.dialogs.motion.leave(dialog, shown, Instant::now());
        true
    }

    /// Trade what a dialog shows for `shown`.
    fn swap_shown(&mut self, shown: &mut Shown) {
        match shown {
            Shown::TrackInfo(shown) => mem::swap(&mut self.info_modal, shown),
            Shown::TagEditor(shown) => mem::swap(&mut self.tag_editor, shown),
            Shown::Crop(shown) => mem::swap(&mut self.crop_editor, shown),
            Shown::LyricsEditor(shown) => mem::swap(&mut self.lyrics_editor, shown),
            Shown::LyricsMatches(shown) => mem::swap(&mut self.lyrics_matches, shown),
            Shown::SongPicker(shown) => mem::swap(&mut self.song_picker, shown),
            Shown::PlaylistDeletion(shown) => mem::swap(&mut self.playlist_deletion, shown),
            Shown::Settings(shown) => mem::swap(&mut self.show_settings, shown),
            Shown::Credits(shown) => mem::swap(&mut self.show_credits, shown),
            Shown::Cover(shown) => mem::swap(&mut self.cover_viewer, shown),
        }
    }

    pub(crate) fn step_dialogs(&mut self, window: &Window) {
        let now = Instant::now();
        let mut dialogs = mem::take(&mut self.dialogs);
        dialogs.motion.step(|dialog| self.dialog_state(dialog), now);
        if dialogs.motion.moving(now) {
            window.request_animation_frame();
        }
        self.dialogs = dialogs;
    }

    /// The dialogs that were closed, to go under the open ones.
    pub(crate) fn render_leaving_dialogs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = Instant::now();
        let mut leaving = mem::take(&mut self.dialogs.motion.leaving);
        let drawn = leaving
            .iter_mut()
            .filter_map(|leaving| {
                self.dialogs.drawing = Some(leaving.look(now));
                self.swap_shown(&mut leaving.shown);
                let drawn = self.render_dialog(leaving.dialog, window, cx);
                self.swap_shown(&mut leaving.shown);
                drawn
            })
            .collect();
        self.dialogs.drawing = None;
        self.dialogs.motion.leaving = leaving;
        drawn
    }

    pub(crate) fn render_open_dialogs(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        ALL.into_iter()
            .filter_map(|dialog| self.render_dialog(dialog, window, cx))
            .collect()
    }

    fn render_dialog(
        &self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match dialog {
            Dialog::TrackInfo => self.render_track_info(cx),
            Dialog::TagEditor => self.render_tag_editor(cx),
            Dialog::Crop => self.render_crop_editor(window, cx),
            Dialog::LyricsEditor => self.render_lyrics_editor(cx),
            Dialog::LyricsMatches => self.render_lyrics_matches(cx),
            Dialog::SongPicker => self.render_song_picker(cx),
            Dialog::PlaylistDeletion => self.render_playlist_deletion(cx),
            Dialog::Settings => self.render_settings(cx),
            Dialog::Credits => self.render_credits(cx),
            Dialog::Cover => self.render_cover_viewer(window, cx),
        }
    }

    /// Put a dialog on top of the rest of the window, wherever it is on its way
    /// in or out.
    pub(super) fn place_dialog(
        &self,
        dialog: Dialog,
        backdrop: Stateful<Div>,
        card: Stateful<Div>,
    ) -> AnyElement {
        let look = self.look_of(dialog);
        let card = card
            .relative()
            .top(px(self.whole_pixels(look.down)))
            .when(look.visible < 1., |d| d.opacity(look.visible));
        let insets = self.window_insets;
        let dim = if dialog == Dialog::Cover {
            COVER_DIM
        } else {
            DIM
        };
        deferred(
            backdrop
                .pt(insets.top)
                .pr(insets.right)
                .pb(insets.bottom)
                .pl(insets.left)
                .bg(with_alpha(0x000000, dim * look.dim))
                .child(card)
                .children(self.leaving_cover()),
        )
        // The licenses are over Settings, which they're opened from.
        .with_priority(if dialog == Dialog::Credits { 3 } else { 2 })
        .into_any_element()
    }

    /// Have a dialog take up the whole window instead. It comes and goes the
    /// same way, but there's nothing around it to dim.
    pub(super) fn place_page(&self, dialog: Dialog, page: Stateful<Div>) -> AnyElement {
        let look = self.look_of(dialog);
        let insets = self.window_insets;
        deferred(
            div()
                .occlude()
                .absolute()
                .inset_0()
                .pt(insets.top)
                .pr(insets.right)
                .pb(insets.bottom)
                .pl(insets.left)
                .bg(rgb(BG))
                .text_color(rgb(TEXT))
                .when(look.visible < 1., |d| d.opacity(look.visible))
                .child(
                    page.relative()
                        .top(px(self.whole_pixels(look.down)))
                        .size_full()
                        .flex()
                        .flex_col(),
                )
                .children(self.leaving_cover()),
        )
        .with_priority(2)
        .into_any_element()
    }

    fn look_of(&self, dialog: Dialog) -> Look {
        self.dialogs.drawing.unwrap_or_else(|| {
            let open = &self.dialogs.motion.open;
            open.iter()
                .find(|open| open.dialog == dialog)
                .map_or(Look::SETTLED, |open| open.look(Instant::now()))
        })
    }

    fn whole_pixels(&self, down: f32) -> f32 {
        let dpr = self.scale_factor.max(1.);
        (scaled(down) * dpr).round() / dpr
    }

    /// Goes over a dialog on its way out, whose buttons are for what's no longer
    /// there.
    fn leaving_cover(&self) -> Option<Div> {
        let leaving = self.dialogs.drawing.is_some();
        leaving.then(|| div().absolute().inset_0().occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: Motion<()> = Motion {
        open: Vec::new(),
        leaving: Vec::new(),
    };

    fn only(open: Dialog, ready: bool) -> impl Fn(Dialog) -> Option<bool> {
        move |dialog| (dialog == open).then_some(ready)
    }

    #[test]
    fn dialogs_come_in_and_go_away() {
        let (start, mut motion) = (Instant::now(), EMPTY);
        let at = |ms| start + Duration::from_millis(ms);
        motion.step(only(Dialog::Settings, true), at(0));
        assert_eq!(motion.open[0].look(at(0)), Look::GONE);
        assert!(motion.moving(at(250)));
        assert_eq!(motion.open[0].look(at(320)), Look::SETTLED);
        assert!(!motion.moving(at(320)));

        motion.leave(Dialog::Settings, (), at(400));
        motion.step(|_| None, at(400));
        assert_eq!(motion.leaving[0].look(at(400)), Look::SETTLED);
        assert!(motion.moving(at(529)));
        motion.step(|_| None, at(530));
        assert!(!motion.moving(at(530)));
    }

    #[test]
    fn the_window_stays_dim_from_one_dialog_to_the_next() {
        let (start, mut motion) = (Instant::now(), EMPTY);
        let at = |ms| start + Duration::from_millis(ms);
        motion.step(only(Dialog::TrackInfo, true), at(0));
        motion.leave(Dialog::TrackInfo, (), at(500));
        motion.step(only(Dialog::TagEditor, false), at(500));
        // Only one of them dims it at a time.
        for ms in [500, 560, 629] {
            motion.step(only(Dialog::TagEditor, true), at(ms));
            assert_eq!(motion.open[0].look(at(ms)).dim, 0.);
            assert_eq!(motion.leaving[0].look(at(ms)).dim, 1.);
        }
        motion.step(only(Dialog::TagEditor, true), at(630));
        assert!(motion.leaving.is_empty());
        assert_eq!(motion.open[0].look(at(630)).dim, 1.);
    }

    #[test]
    fn a_dialog_opened_again_goes_on_from_where_it_was() {
        let (start, mut motion) = (Instant::now(), EMPTY);
        let at = |ms| start + Duration::from_millis(ms);
        motion.step(only(Dialog::Settings, true), at(0));
        motion.leave(Dialog::Settings, (), at(500));
        motion.step(|_| None, at(500));
        let before = motion.leaving[0].look(at(560));
        motion.step(only(Dialog::Settings, true), at(560));
        assert!(motion.leaving.is_empty());
        assert_eq!(motion.open[0].look(at(560)), before);
    }

    #[test]
    fn a_dialog_waits_a_moment_for_what_it_shows() {
        let (start, mut motion) = (Instant::now(), EMPTY);
        let at = |ms| start + Duration::from_millis(ms);
        motion.step(only(Dialog::TagEditor, false), at(0));
        motion.step(only(Dialog::TagEditor, false), at(249));
        assert_eq!(motion.open[0].look(at(249)).visible, 0.);
        motion.step(only(Dialog::TagEditor, false), at(250));
        assert!(motion.open[0].look(at(400)).visible > 0.99);
    }

    #[test]
    fn what_was_never_drawn_does_not_fade_out() {
        let mut motion = EMPTY;
        motion.leave(Dialog::Crop, (), Instant::now());
        assert!(motion.leaving.is_empty());
    }
}
