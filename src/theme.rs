//! Colours and sizes shared by every view, and how they scale with the window.

use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};

use gpui::{Hsla, Rgba, rgb};

/// Song rows hold two lines: title and artist.
pub(crate) const ROW_HEIGHT: f32 = 68.;

/// Album-art thumbnails in track rows.
pub(crate) const THUMB_SIZE: f32 = 52.;
/// Album column in song lists. It gives way before the title does.
pub(crate) const ALBUM_WIDTH: f32 = 210.;
/// Narrowest the title column gets (unscaled).
pub(crate) const TITLE_MIN_WIDTH: f32 = 190.;
/// Narrowest a song table gets with all its columns. With less room than this
/// it slides sideways.
pub(crate) const TABLE_MIN_WIDTH: f32 = 720.;
/// Room the sidebar always leaves for the page beside it.
pub(crate) const PAGE_MIN_WIDTH: f32 = 560.;

/// Base rem (all text and rem-based spacing) at the reference window width.
pub(crate) const BASE_REM: f32 = 20.;

/// Window width the fixed sizes above were tuned for.
const REFERENCE_WIDTH: f32 = 1320.;

/// `f32::to_bits` of the current UI scale (1.0 at `REFERENCE_WIDTH`).
pub(crate) static UI_SCALE_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Gentle UI scale for a window width: grows half as fast as the width and is
/// clamped so small windows stay usable and very wide ones don't get cartoonish.
pub(crate) fn ui_scale_for_width(width: f32) -> f32 {
    (1. + (width / REFERENCE_WIDTH - 1.) * 0.5).clamp(0.92, 1.15)
}

/// Current UI scale, updated from the window width at the start of each render.
pub(crate) fn ui_scale() -> f32 {
    f32::from_bits(UI_SCALE_BITS.load(AtomicOrdering::Relaxed))
}

/// Song-row height at the current scale (rows hold two lines of rem text).
pub(crate) fn row_height() -> f32 {
    (ROW_HEIGHT * ui_scale()).round()
}

/// Row thumbnail size at the current scale.
pub(crate) fn thumb_size() -> f32 {
    (THUMB_SIZE * ui_scale()).round()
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
    fn ui_scale_follows_width_gently_and_is_clamped() {
        assert!((ui_scale_for_width(1320.) - 1.0).abs() < 1e-6);
        // 20% wider window -> 10% bigger UI.
        assert!((ui_scale_for_width(1584.) - 1.1).abs() < 1e-4);
        // Huge and tiny windows hit the clamps.
        assert_eq!(ui_scale_for_width(3840.), 1.15);
        assert_eq!(ui_scale_for_width(600.), 0.92);
        // Monotonic in between.
        assert!(ui_scale_for_width(1200.) < ui_scale_for_width(1400.));
    }
}
