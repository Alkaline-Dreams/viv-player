//! Native GPUI HSV color picker + RGB/HSV color math.
//!
//! Shared between the playlist cover gradient stop pickers (Start / End)
//! and Settings → Custom Accent colour.

use gpui::{
    Context, Div, Hsla, MouseButton, MouseDownEvent, Stateful, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative, rgb,
};

use crate::{
    ActiveInput, BG, BUTTON, MUTED, MusicPlayer, PANEL, SliderKind, TEXT, TRACK_BG,
    icons::{Icon, icon},
    settings::palette,
    with_alpha,
};

/// Which color property the active inline color picker is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorPickerTarget {
    Accent,
    PlaylistGradientStart(usize),
    PlaylistGradientEnd(usize),
}

/// Live HSV + hex buffer state for the open color picker. Keeping `(h, s, v)`
/// separate from RGB prevents hue/saturation jumping when dragging through
/// black (`v = 0`) or white (`s = 0`).
#[derive(Clone, Debug)]
pub(crate) struct ColorPickerState {
    pub(crate) target: ColorPickerTarget,
    pub(crate) h: f32,
    pub(crate) s: f32,
    pub(crate) v: f32,
    pub(crate) hex_buf: String,
}

impl ColorPickerState {
    pub(crate) fn new(target: ColorPickerTarget, color: u32) -> Self {
        let color = color & 0x00ff_ffff;
        let (h, s, v) = rgb_to_hsv(color);
        Self {
            target,
            h,
            s,
            v,
            hex_buf: format_hex(color),
        }
    }

    pub(crate) fn rgb(&self) -> u32 {
        hsv_to_rgb(self.h, self.s, self.v)
    }

    pub(crate) fn set_sv(&mut self, s: f32, v: f32) -> u32 {
        self.s = s.clamp(0., 1.);
        self.v = v.clamp(0., 1.);
        let c = self.rgb();
        self.hex_buf = format_hex(c);
        c
    }

    pub(crate) fn set_hue(&mut self, h: f32) -> u32 {
        self.h = h.clamp(0., 360.) % 360.;
        let c = self.rgb();
        self.hex_buf = format_hex(c);
        c
    }

    pub(crate) fn set_rgb(&mut self, color: u32) -> u32 {
        let color = color & 0x00ff_ffff;
        let (h, s, v) = rgb_to_hsv(color);
        if s > 0.001 && v > 0.001 {
            self.h = h;
        }
        self.s = s;
        self.v = v;
        self.hex_buf = format_hex(color);
        color
    }
}

/// Curated quick-pick colour swatches shown below the Hue slider.
const QUICK_SWATCHES: [u32; 12] = [
    0xef4444, // Red
    0xf97316, // Orange
    0xfacc15, // Yellow
    0x22c55e, // Green
    0x14b8a6, // Teal
    0x06b6d4, // Cyan
    0x3b82f6, // Blue
    0x6366f1, // Indigo
    0x8b5cf6, // Violet
    0xd946ef, // Fuchsia
    0xec4899, // Pink
    0x475569, // Slate
];

/// Convert a 24-bit `0xRRGGBB` colour to `(hue_deg [0, 360), sat [0, 1], val [0, 1])`.
pub fn rgb_to_hsv(color: u32) -> (f32, f32, f32) {
    let r = ((color >> 16) & 0xff) as f32 / 255.;
    let g = ((color >> 8) & 0xff) as f32 / 255.;
    let b = (color & 0xff) as f32 / 255.;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.
    } else if (max - r).abs() < 1e-6 {
        60. * (((g - b) / delta).rem_euclid(6.))
    } else if (max - g).abs() < 1e-6 {
        60. * (((b - r) / delta) + 2.)
    } else {
        60. * (((r - g) / delta) + 4.)
    };
    let s = if max < 1e-6 { 0. } else { delta / max };
    (h % 360., s.clamp(0., 1.), max.clamp(0., 1.))
}

/// Convert HSV `(hue_deg, sat, val)` to a 24-bit `0xRRGGBB` integer.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(360.);
    let s = s.clamp(0., 1.);
    let v = v.clamp(0., 1.);
    let c = v * s;
    let x = c * (1. - ((h / 60.) % 2. - 1.).abs());
    let m = v - c;
    let (r, g, b) = match h {
        h if h < 60. => (c, x, 0.),
        h if h < 120. => (x, c, 0.),
        h if h < 180. => (0., c, x),
        h if h < 240. => (0., x, c),
        h if h < 300. => (x, 0., c),
        _ => (c, 0., x),
    };
    let ch = |u: f32| ((u + m).clamp(0., 1.) * 255.).round() as u32;
    (ch(r) << 16) | (ch(g) << 8) | ch(b)
}

/// Linearly blend two 24-bit RGB colours (`t = 0` -> `base`, `t = 1` -> `tint`).
pub fn blend_rgb(base: u32, tint: u32, t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let mix = |shift: u32| -> u32 {
        let a = ((base >> shift) & 0xff) as f32;
        let b = ((tint >> shift) & 0xff) as f32;
        (a + (b - a) * t).clamp(0., 255.).round() as u32
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

pub fn format_hex(color: u32) -> String {
    format!("#{:06X}", color & 0x00ff_ffff)
}

/// Parse `#RRGGBB`, `RRGGBB`, or `#RGB` / `RGB` into a 24-bit `0xRRGGBB` value.
pub fn parse_hex(raw: &str) -> Option<u32> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    match s.len() {
        6 => u32::from_str_radix(s, 16).ok(),
        3 => {
            let v = u32::from_str_radix(s, 16).ok()?;
            let r = (v >> 8) & 0xf;
            let g = (v >> 4) & 0xf;
            let b = v & 0xf;
            Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
        }
        _ => None,
    }
}

impl MusicPlayer {
    /// Inline HSV colour picker rendered when `self.color_picker` matches `target`.
    pub(crate) fn render_color_picker(
        &self,
        target: ColorPickerTarget,
        heading: &str,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let picker = self.color_picker.as_ref().filter(|p| p.target == target)?;
        let current_rgb = picker.rgb();
        let pure_hue = hsv_to_rgb(picker.h, 1., 1.);
        let s_frac = picker.s.clamp(0., 1.);
        let v_inv_frac = (1. - picker.v).clamp(0., 1.);
        let h_frac = (picker.h / 360.).clamp(0., 1.);
        let editing_hex = self.active_input == Some(ActiveInput::ColorHex);
        let hex_display = if editing_hex {
            format!("{}|", picker.hex_buf)
        } else {
            format_hex(current_rgb)
        };

        let sv_bounds = self.color_sv_bounds.clone();
        let hue_bounds = self.color_hue_bounds.clone();

        const SV_HEIGHT: f32 = 144.;
        const RETICLE: f32 = 16.;
        const HUE_HEIGHT: f32 = 16.;

        let sv_box = div()
            .id("color-sv-box")
            .relative()
            .w_full()
            .h(px(SV_HEIGHT))
            .rounded_lg()
            .overflow_hidden()
            .cursor_pointer()
            .border_1()
            .border_color(with_alpha(0xffffff, 0.12))
            // Bottom layer: white -> pure hue horizontally (HSV with V = 1).
            .bg(linear_gradient(
                90.,
                linear_color_stop(rgb(0xffffff), 0.),
                linear_color_stop(rgb(pure_hue), 1.),
            ))
            // Top layer: transparent -> opaque black vertically (scales by V).
            .child(
                div()
                    .absolute()
                    .size_full()
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(with_alpha(0x000000, 0.), 0.),
                        linear_color_stop(with_alpha(0x000000, 1.), 1.),
                    )),
            )
            // Reticle
            .child(
                div()
                    .absolute()
                    .left(relative(s_frac))
                    .top(relative(v_inv_frac))
                    .ml(px(-RETICLE / 2.))
                    .mt(px(-RETICLE / 2.))
                    .size(px(RETICLE))
                    .rounded_full()
                    .bg(rgb(current_rgb))
                    .border_2()
                    .border_color(Hsla::from(rgb(0xffffff)))
                    .shadow_md(),
            )
            .child(
                canvas(move |b, _, _| sv_bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.active_input = None;
                    this.begin_drag(SliderKind::ColorSv, ev.position, cx);
                    cx.stop_propagation();
                }),
            );

        let hue_seg = |a: u32, b: u32| {
            div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(a), 0.),
                linear_color_stop(rgb(b), 1.),
            ))
        };

        let hue_bar = div()
            .id("color-hue-bar")
            .relative()
            .w_full()
            .h(px(HUE_HEIGHT))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(HUE_HEIGHT))
                    .rounded_full()
                    .overflow_hidden()
                    .border_1()
                    .border_color(with_alpha(0xffffff, 0.12))
                    .flex()
                    .child(hue_seg(0xff0000, 0xffff00))
                    .child(hue_seg(0xffff00, 0x00ff00))
                    .child(hue_seg(0x00ff00, 0x00ffff))
                    .child(hue_seg(0x00ffff, 0x0000ff))
                    .child(hue_seg(0x0000ff, 0xff00ff))
                    .child(hue_seg(0xff00ff, 0xff0000)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(h_frac))
                    .ml(px(-8.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(pure_hue))
                    .border_2()
                    .border_color(Hsla::from(rgb(0xffffff)))
                    .shadow_md(),
            )
            .child(
                canvas(move |b, _, _| hue_bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.active_input = None;
                    this.begin_drag(SliderKind::ColorHue, ev.position, cx);
                    cx.stop_propagation();
                }),
            );

        let quick_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .children(QUICK_SWATCHES.into_iter().enumerate().map(|(i, swatch)| {
                let active = swatch == current_rgb;
                div()
                    .id(("cp-swatch", i))
                    .size(px(22.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(swatch))
                    .border_2()
                    .border_color(if active {
                        Hsla::from(rgb(0xffffff))
                    } else {
                        with_alpha(0xffffff, 0.12)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_color_picker_rgb(swatch, cx);
                    }))
            }));

        Some(
            div()
                .id("inline-color-picker")
                .p_3()
                .rounded_xl()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(Hsla::from(rgb(TRACK_BG)))
                .flex()
                .flex_col()
                .gap_2p5()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .size(px(18.))
                                        .rounded(px(5.))
                                        .bg(rgb(current_rgb))
                                        .border_1()
                                        .border_color(with_alpha(0xffffff, 0.25)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT))
                                        .child(heading.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("color-hex-input")
                                        .h(px(28.))
                                        .w(px(96.))
                                        .px_2()
                                        .rounded_md()
                                        .bg(rgb(BG))
                                        .border_1()
                                        .border_color(if editing_hex {
                                            Hsla::from(rgb(palette().accent))
                                        } else {
                                            Hsla::from(rgb(TRACK_BG))
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_text()
                                        .text_xs()
                                        .text_color(rgb(TEXT))
                                        .child(hex_display)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.focus_color_hex(window, cx);
                                                cx.stop_propagation();
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("color-picker-close")
                                        .size(px(24.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(BUTTON)))
                                        .child(icon(Icon::Close, 13., MUTED))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_color_picker(cx);
                                        })),
                                ),
                        ),
                )
                .child(sv_box)
                .child(hue_bar)
                .child(quick_row),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_hsv_round_trips_accurately() {
        for &c in &[
            0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x5b8cff, 0xe0773a, 0x3fbf7f,
            0x9a7bff, 0xf06292, 0x808080, 0x123456,
        ] {
            let (h, s, v) = rgb_to_hsv(c);
            let out = hsv_to_rgb(h, s, v);
            for shift in [16, 8, 0] {
                let a = ((c >> shift) & 0xff) as i32;
                let b = ((out >> shift) & 0xff) as i32;
                assert!(
                    (a - b).abs() <= 1,
                    "round-trip drift for #{c:06x} -> #{out:06x}"
                );
            }
        }
    }

    #[test]
    fn parses_six_and_three_digit_hex_codes() {
        assert_eq!(parse_hex("#5b8cff"), Some(0x5b8cff));
        assert_eq!(parse_hex("E0773A"), Some(0xe0773a));
        assert_eq!(parse_hex("#f0a"), Some(0xff00aa));
        assert_eq!(parse_hex("xyz"), None);
        assert_eq!(format_hex(0x050a0f), "#050A0F");
    }

    #[test]
    fn blend_rgb_interpolates_endpoints_and_midpoint() {
        assert_eq!(blend_rgb(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(blend_rgb(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(blend_rgb(0x000000, 0x646464, 0.5), 0x323232);
    }
}
