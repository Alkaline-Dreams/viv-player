//! Colours and sizes shared by every view, and how they scale with the window.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering as AtomicOrdering};

use gpui::{Hsla, Rgba, rgb};

/// Song rows hold two lines: title and artist.
pub(crate) const ROW_HEIGHT: f32 = 68.;

/// Album-art thumbnails in track rows.
pub(crate) const THUMB_SIZE: f32 = 52.;
/// The same on a phone, where text is at its smallest otherwise.
const PHONE_ROW_HEIGHT: f32 = 75.;
const PHONE_THUMB_SIZE: f32 = 60.;
/// Narrowest the album column in song lists is, unless there's no room for the
/// title.
pub(crate) const ALBUM_WIDTH: f32 = 180.;
/// Narrowest the title column gets (unscaled).
pub(crate) const TITLE_MIN_WIDTH: f32 = 220.;
/// Narrowest a song table gets with all its columns. With less room than this
/// it slides sideways.
pub(crate) const TABLE_MIN_WIDTH: f32 = 700.;
/// Room the sidebar always leaves for the page beside it.
pub(crate) const PAGE_MIN_WIDTH: f32 = 560.;

/// Base rem (all text and rem-based spacing) at the reference window width.
pub(crate) const BASE_REM: f32 = 20.;

/// Window size the fixed sizes above were tuned for.
const REFERENCE_WIDTH: f32 = 1320.;
const REFERENCE_HEIGHT: f32 = 880.;

/// `f32::to_bits` of the current UI scale (1.0 at the reference size).
pub(crate) static UI_SCALE_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Whether songs are listed as on a phone. Set along with the scale.
pub(crate) static PHONE_ROWS: AtomicBool = AtomicBool::new(false);

fn for_rows(usual: f32, on_phone: f32) -> f32 {
    let phone = PHONE_ROWS.load(AtomicOrdering::Relaxed);
    ((if phone { on_phone } else { usual }) * ui_scale()).round()
}

/// Gentle UI scale for a window: grows half as fast as whichever side has less
/// room, so that a wide but short window doesn't get large text and few rows.
/// Clamped to stay readable in small windows and not cartoonish in huge ones.
pub(crate) fn ui_scale_for(width: f32, height: f32) -> f32 {
    let room = (width / REFERENCE_WIDTH).min(height / REFERENCE_HEIGHT);
    (1. + (room - 1.) * 0.5).clamp(0.8, 1.35)
}

/// Current UI scale, updated from the window size at the start of each render.
pub(crate) fn ui_scale() -> f32 {
    f32::from_bits(UI_SCALE_BITS.load(AtomicOrdering::Relaxed))
}

/// Song-row height at the current scale (rows hold two lines of rem text).
pub(crate) fn row_height() -> f32 {
    for_rows(ROW_HEIGHT, PHONE_ROW_HEIGHT)
}

/// Row thumbnail size at the current scale.
pub(crate) fn thumb_size() -> f32 {
    for_rows(THUMB_SIZE, PHONE_THUMB_SIZE)
}

/// Corner radius of everything with corners: covers, buttons, menus, dialogs.
pub(crate) const CORNER: f32 = 3.;

// Plain greys, so the covers and the accent are the only colour on screen.

/// The frame around the content, and dialogs. Matches Windows' dark title bar.
pub(crate) const PANEL: u32 = 0x202020;

/// Behind lists and inside text boxes.
pub(crate) const BG: u32 = 0x181818;

pub(crate) const ROW_HOVER: u32 = 0x2a2a2a;

/// The playing row and the open page in the sidebar.
pub(crate) const SELECTED: u32 = 0x303030;

pub(crate) const BUTTON: u32 = 0x303030;

pub(crate) const BUTTON_HOVER: u32 = 0x3d3d3d;

/// Slider tracks, hairlines and empty covers.
pub(crate) const TRACK_BG: u32 = 0x3a3a3a;

pub(crate) const THUMB: u32 = 0xf2f2f2;

pub(crate) const TEXT: u32 = 0xe9e9e9;

pub(crate) const MUTED: u32 = 0xa0a0a0;

pub(crate) const DIM: u32 = 0x7d7d7d;
pub(crate) const ERROR: u32 = 0xff6b6b;

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn with_alpha(color: u32, alpha: f32) -> Hsla {
    Rgba {
        a: alpha,
        ..rgb(color)
    }
    .into()
}

/// Under the pointer, on a row of a list. It lightens what's behind it, so that
/// a page's colors show through.
pub(crate) fn row_hover() -> Hsla {
    with_alpha(0xffffff, 0.08)
}

/// The same for buttons that are just an icon or words. They can be on a row.
pub(crate) fn button_hover() -> Hsla {
    with_alpha(0xffffff, 0.1)
}

/// How bright `color` looks, from 0 to 1.
fn luminance(color: u32) -> f32 {
    let linear = |shift: u32| {
        let c = ((color >> shift) & 0xff) as f32 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

/// Black or white, whichever is easier to read on `color`.
pub(crate) fn text_on(color: u32) -> u32 {
    // Where black and white have the same contrast.
    if luminance(color) > 0.179 {
        0x111111
    } else {
        0xffffff
    }
}

/// For a large icon on `color`: white unless that's hard to see.
pub(crate) fn icon_on(color: u32) -> u32 {
    // Where the contrast with white is 3 to 1, enough for large shapes.
    if luminance(color) > 0.3 {
        0x111111
    } else {
        0xffffff
    }
}

/// How much accent color is behind the playing song and the open page.
pub(crate) const PLAYING_ALPHA: f32 = 0.08;

/// Lines between things that can have a cover's color behind them.
pub(crate) const LINE_ALPHA: f32 = 0.09;

/// A fixed size scaled with the window.
pub(crate) fn scaled(v: f32) -> f32 {
    (v * ui_scale()).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stays_readable_on_any_accent() {
        assert_eq!(text_on(0xffffff), 0x111111);
        assert_eq!(text_on(0xfacc15), 0x111111);
        assert_eq!(text_on(0xf06292), 0x111111);
        assert_eq!(text_on(0x000000), 0xffffff);
        assert_eq!(text_on(0x1e3a8a), 0xffffff);
    }

    #[test]
    fn ui_scale_follows_the_side_with_less_room() {
        assert!((ui_scale_for(1320., 880.) - 1.0).abs() < 1e-6);
        // 20% larger window -> 10% bigger UI.
        assert!((ui_scale_for(1584., 1056.) - 1.1).abs() < 1e-4);
        // More room on one side alone changes nothing.
        assert_eq!(ui_scale_for(3440., 880.), 1.);
        assert_eq!(ui_scale_for(1320., 2000.), 1.);
        // Huge and tiny windows hit the clamps.
        assert_eq!(ui_scale_for(3840., 2160.), 1.35);
        assert_eq!(ui_scale_for(600., 400.), 0.8);
    }
}
