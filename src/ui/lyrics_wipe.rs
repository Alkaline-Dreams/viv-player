//! The lyric being sung, drawn over the rest of the window in a view of its own.
//! Once painted, the graphics card moves it through its wipe by itself. See
//! [`super::layers`].

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Bounds, ContentMask, Context, Hsla, Pixels, SharedString, TextStyle, WeakEntity, Window,
    canvas, prelude::*,
};

use crate::{
    app::MusicPlayer,
    lyrics::sweep::{self, EdgeFade, Swept},
};

/// The line to draw and where. The lyrics fill this in as they're drawn; it's
/// empty while there's nothing to draw over them.
pub(crate) struct WipedLine {
    /// Which of the song's lines it is.
    pub(crate) ix: usize,
    pub(crate) text: SharedString,
    pub(crate) style: TextStyle,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) fade: EdgeFade,
    /// How far it has become the current line, 0..=1.
    pub(crate) emphasis: f32,
    /// Its colors before and after the wipe.
    pub(crate) colors: (Hsla, Hsla),
    /// Once it's painted.
    pub(crate) swept: Option<Swept>,
}

pub(crate) type SharedLine = Rc<RefCell<Option<WipedLine>>>;

/// Draws the line as far through its wipe as the song is.
pub(crate) struct WipeLayer {
    player: WeakEntity<MusicPlayer>,
    line: SharedLine,
}

impl WipeLayer {
    pub(crate) fn new(player: WeakEntity<MusicPlayer>, line: SharedLine) -> Self {
        Self { player, line }
    }
}

impl Render for WipeLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.clone();
        let line = self.line.clone();
        canvas(
            |_, _, _| {},
            // The player has been drawn by now, so the line is where it belongs.
            move |_, (), window, cx| {
                let mut line = line.borrow_mut();
                let Some(line) = line.as_mut() else {
                    return;
                };
                let sweep = player
                    .upgrade()
                    .and_then(|player| player.read(cx).sweep_of(line.ix));
                let Some(sweep) = sweep else {
                    return;
                };
                let clip = ContentMask {
                    bounds: line.fade.view,
                };
                line.swept = window.with_content_mask(Some(clip), |window| {
                    sweep::paint_swept(
                        &line.text,
                        &line.style,
                        &sweep,
                        line.emphasis,
                        line.colors,
                        line.fade,
                        line.bounds,
                        window,
                        cx,
                    )
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}
