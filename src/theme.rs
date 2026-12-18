//! Colours and sizes shared by every view, and how they scale with the window.

use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};

use gpui::{Hsla, Rgba, rgb};

/// Song rows hold two lines: title and artist.
pub(crate) const ROW_HEIGHT: f32 = 68.;

/// Album-art thumbnails in track rows.
pub(crate) const THUMB_SIZE: f32 = 52.;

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

pub(crate) const SIDEBAR_BG: u32 = 0x121419;

pub(crate) const BG: u32 = 0x16181d;

pub(crate) const PANEL: u32 = 0x1e2128;

pub(crate) const ROW_HOVER: u32 = 0x2a2e37;

pub(crate) const BUTTON: u32 = 0x2c313b;

pub(crate) const BUTTON_HOVER: u32 = 0x3a404d;

pub(crate) const TRACK_BG: u32 = 0x343944;

pub(crate) const THUMB: u32 = 0xf2f4f8;

pub(crate) const TEXT: u32 = 0xe6e8ee;

pub(crate) const MUTED: u32 = 0x8a90a0;

pub(crate) const DIM: u32 = 0x5d6270;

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

/// A fixed size scaled with the window.
pub(crate) fn scaled(v: f32) -> f32 {
    (v * ui_scale()).round()
}

#[cfg(test)]
mod tests {
    use super::*;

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
