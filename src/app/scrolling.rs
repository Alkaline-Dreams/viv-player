//! Sliders, scrollbars, smooth scrolling and auto-scroll while dragging.

use std::time::Instant;

use gpui::{Context, Pixels, Point, ScrollHandle, UniformListScrollHandle, Window, point, px};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget, SliderKind},
    },
    settings,
    theme::{ALBUM_WIDTH, TABLE_MIN_WIDTH, row_height, scaled, ui_scale},
    ui::{
        smooth_scroll::SmoothScroll,
        widgets::{fraction_in, fraction_y_in},
    },
};

/// Where a scrollbar's thumb sits, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollbarGeom {
    /// Top of the track the thumb runs in (window y).
    pub(crate) track_top: f32,
    pub(crate) track_h: f32,
    /// Thumb top relative to `track_top`.
    pub(crate) thumb_top: f32,
    pub(crate) thumb_h: f32,
    /// Largest scroll distance.
    pub(crate) max: f32,
}

/// Inset of the scrollbar track from the list's top and bottom edges.
pub(crate) const SCROLLBAR_INSET: f32 = 4.;

const SCROLLBAR_MIN_THUMB: f32 = 36.;

/// Lay out a scrollbar for a list `view_h` tall starting at window y `top`,
/// scrolled `scroll` of `max`. None when there's nothing to scroll.
pub(crate) fn scrollbar_layout(
    top: f32,
    view_h: f32,
    max: f32,
    scroll: f32,
) -> Option<ScrollbarGeom> {
    let track_h = view_h - 2. * SCROLLBAR_INSET;
    if max <= 1. || track_h <= SCROLLBAR_MIN_THUMB {
        return None;
    }
    let thumb_h = (track_h * view_h / (view_h + max)).clamp(SCROLLBAR_MIN_THUMB, track_h);
    let thumb_top = scroll.clamp(0., max) / max * (track_h - thumb_h);
    Some(ScrollbarGeom {
        track_top: top + SCROLLBAR_INSET,
        track_h,
        thumb_top,
        thumb_h,
        max,
    })
}

/// Scroll distance that puts the thumb's top at `thumb_top` (relative to the track).
pub(crate) fn scroll_for_thumb(geom: &ScrollbarGeom, thumb_top: f32) -> f32 {
    let room = (geom.track_h - geom.thumb_h).max(1.);
    (thumb_top / room).clamp(0., 1.) * geom.max
}

const AUTOSCROLL_ZONE: f32 = 56.;

const AUTOSCROLL_MAX_SPEED: f32 = 900.;

fn autoscroll_velocity(y: f32, top: f32, bottom: f32) -> f32 {
    let zone = AUTOSCROLL_ZONE.min((bottom - top) / 3.);
    let depth = if y < top + zone {
        -((top + zone - y) / zone)
    } else if y > bottom - zone {
        (y - (bottom - zone)) / zone
    } else {
        return 0.;
    };
    let depth = depth.clamp(-1., 1.);
    depth * depth.abs() * AUTOSCROLL_MAX_SPEED
}

fn gap_at(content_y: f32, row_height: f32, len: usize) -> usize {
    ((content_y / row_height).round().max(0.) as usize).min(len)
}

impl MusicPlayer {
    pub(crate) fn step_smooth_scroll(&mut self, window: &mut Window) {
        let mut moving = match self.nav {
            _ if self.full_view.open => self.lyrics_smooth.step(),
            NavView::Queue => self.playlist_smooth.step(),
            NavView::Lyrics => self.lyrics_smooth.step(),
            NavView::Stats => self.stats_smooth.step(),
            NavView::Albums | NavView::Artists => self.grid_smooth.step(),
            NavView::ArtistDetail(_) => {
                self.library_smooth.step() | self.artist_albums_smooth.step()
            }
            _ => self.library_smooth.step(),
        };
        moving |= self.sidebar_smooth.step();
        if self.show_settings {
            moving |= self.settings_smooth.step();
        }
        if self.show_credits {
            moving |= self.credits_smooth.step();
        }
        if self.info_modal.is_some() {
            moving |= self.info_smooth.step();
        }
        if self.tag_editor.is_some() {
            moving |= self.editor_smooth.step();
        }
        if self.song_picker.is_some() {
            moving |= self.picker_smooth.step();
        }
        if self.picking_playlist_icon.is_some() {
            moving |= self.cover_smooth.step();
        }
        if moving {
            window.request_animation_frame();
        }
    }

    pub(crate) fn update_drop_gap(&mut self) {
        let len = self.tracks.len();
        let scroll = self.playlist_scroll.clone();
        self.update_drop_gap_for(len, &scroll);
    }

    pub(crate) fn update_drop_gap_for(&mut self, len: usize, scroll: &UniformListScrollHandle) {
        let scroll_y = -scroll.0.borrow().base_handle.offset().y;
        // Nothing goes above the playing song, and it stays where it is.
        let first_gap = usize::from(self.nav == NavView::Queue && self.current.is_some());
        let held = self.held_gap(first_gap);
        let Some(drag) = &mut self.drag else { return };
        if held.is_some() {
            drag.gap = held;
            return;
        }
        if drag.from < first_gap && !drag.many {
            drag.gap = None;
            return;
        }
        drag.gap = drag.list.contains(&drag.pointer).then(|| {
            let content_y = drag.pointer.y - drag.list.top() + scroll_y;
            gap_at(f32::from(content_y), row_height(), len).max(first_gap)
        });
    }

    pub(crate) fn step_autoscroll(&mut self, window: &mut Window) {
        let Some(drag) = &mut self.drag else { return };
        let list = drag.list;
        let x = drag.pointer.x;
        let velocity = if x >= list.left() && x <= list.right() {
            autoscroll_velocity(
                f32::from(drag.pointer.y),
                f32::from(list.top()),
                f32::from(list.bottom()),
            )
        } else {
            0.
        };
        if velocity == 0. {
            drag.last_frame = None;
            return;
        }

        let now = Instant::now();
        let dt = drag
            .last_frame
            .map_or(1. / 60., |t| now.duration_since(t).as_secs_f32().min(0.05));
        drag.last_frame = Some(now);

        let (scroll_handle, row_len, _) = self.dragged_list();
        let handle = scroll_handle.0.borrow().base_handle.clone();
        let max = f32::from(handle.max_offset().y).max(0.);
        let old = -f32::from(handle.offset().y);
        let new = (old + velocity * dt).clamp(0., max);
        if new != old {
            handle.set_offset(point(px(0.), px(-new)));
            if matches!(self.nav, NavView::Playlist(_)) {
                self.library_smooth.sync();
            } else {
                self.playlist_smooth.sync();
            }
            self.update_drop_gap_for(row_len, &scroll_handle);
        }
        window.request_animation_frame();
    }

    pub(crate) fn begin_drag(
        &mut self,
        kind: SliderKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if (kind == SliderKind::Seek || kind == SliderKind::LyricsWaveform) && !self.can_seek() {
            return;
        }
        self.dragging = Some(kind);
        self.update_drag(position, cx);
    }

    pub(crate) fn update_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.dragging {
            Some(SliderKind::Seek) => {
                self.seek_preview = Some(fraction_in(self.seek_bounds.get(), position));
                cx.notify();
            }
            Some(SliderKind::LyricsWaveform) => self.scrub_lyrics_waveform(position, cx),
            Some(SliderKind::Cover) => self.drag_cover(position, cx),
            Some(SliderKind::Player) => self.pull_player(position, cx),
            Some(SliderKind::Volume) => {
                let v = fraction_in(self.volume_bounds.get(), position);
                self.set_volume(v, cx);
            }
            Some(SliderKind::ColorSv) => {
                let b = self.color_sv_bounds.get();
                let s = fraction_in(b, position);
                let v = 1.0 - fraction_y_in(b, position);
                if let Some((target, c)) = self.color_picker.as_mut().map(|cp| {
                    let c = cp.set_sv(s, v);
                    (cp.target, c)
                }) {
                    self.apply_color_to_target(target, c, cx);
                }
            }
            Some(SliderKind::ColorHue) => {
                let h = (fraction_in(self.color_hue_bounds.get(), position) * 359.99)
                    .clamp(0.0, 359.99);
                if let Some((target, c)) = self.color_picker.as_mut().map(|cp| {
                    let c = cp.set_hue(h);
                    (cp.target, c)
                }) {
                    self.apply_color_to_target(target, c, cx);
                }
            }
            Some(SliderKind::CropMove | SliderKind::CropZoom) => self.drag_crop(position, cx),
            Some(SliderKind::Viewer) => self.drag_viewer(position, cx),
            Some(SliderKind::Scrollbar(target)) => {
                let handle = self.scroll_handle_for(target);
                if let Some(geom) = self.scrollbar_geom(target) {
                    let thumb_top = f32::from(position.y) - geom.track_top - self.scrollbar_grab;
                    let scroll = scroll_for_thumb(&geom, thumb_top);
                    handle.set_offset(point(handle.offset().x, px(-scroll)));
                    self.smooth_for(target).sync();
                    cx.notify();
                }
            }
            Some(SliderKind::TextSelect) => {
                let at = self.rename_layout.borrow().index_at(f32::from(position.x));
                if let (Some(i), Some(edit)) = (at, self.rename_edit.as_mut()) {
                    edit.set_cursor(i, true);
                    cx.notify();
                }
            }
            Some(SliderKind::TagSelect(ix)) => {
                self.tag_drag_select(ix, f32::from(position.x), cx);
            }
            Some(SliderKind::PickerSelect) => {
                self.picker_drag_select(f32::from(position.x), cx);
            }
            Some(SliderKind::LyricSelect) => self.lyric_drag_select(position, cx),
            Some(SliderKind::SearchSelect) => {
                let at = self.search_layout.borrow().index_at(f32::from(position.x));
                if let Some(i) = at {
                    self.search_edit.set_cursor(i, true);
                    cx.notify();
                }
            }
            Some(SliderKind::Table) => {
                let (pressed_at, offset) = self.table_slide.grab;
                let moved = f32::from(position.x) - pressed_at;
                if moved.abs() > 4. {
                    self.table_slide.dragged = true;
                }
                if self.table_slide.dragged {
                    self.slide_table_to(offset - moved, cx);
                }
            }
            Some(SliderKind::Sidebar) => {
                // The sidebar starts at the window's left edge, so the pointer's
                // x is the new width; store it unscaled.
                let base = (f32::from(position.x) / ui_scale())
                    .clamp(settings::SIDEBAR_MIN, self.sidebar_max())
                    .round();
                if base != self.settings.sidebar_width {
                    self.settings.sidebar_width = base;
                    cx.notify();
                }
            }
            None => {}
        }
    }

    /// Rows are `ratio` times as tall as they were: keep the same songs in view.
    pub(crate) fn keep_rows_in_view(&mut self, ratio: f32) {
        for list in [
            &self.library_scroll,
            &self.playlist_scroll,
            &self.picker_scroll,
        ] {
            let handle = list.0.borrow().base_handle.clone();
            let at = handle.offset();
            handle.set_offset(point(at.x, at.y * ratio));
        }
        self.library_smooth.sync();
        self.playlist_smooth.sync();
        self.picker_smooth.sync();
    }

    /// How wide the album column is. It gets a share of what a wide table has
    /// to spare, so that it isn't far from the titles.
    pub(crate) fn album_column_width(&self) -> f32 {
        let spare = self.table_width() - scaled(TABLE_MIN_WIDTH);
        (scaled(ALBUM_WIDTH) + spare * 0.45).round()
    }

    /// How wide the open song table is: the page, unless that's too narrow.
    pub(crate) fn table_width(&self) -> f32 {
        if self.compact_layout() {
            return self.page_width();
        }
        self.page_width().max(scaled(TABLE_MIN_WIDTH))
    }

    /// How far the table can slide sideways; 0 when all of it fits.
    pub(crate) fn table_overhang(&self) -> f32 {
        self.table_width() - self.page_width()
    }

    pub(crate) fn slide_table_to(&mut self, offset: f32, cx: &mut Context<Self>) {
        let offset = offset.clamp(0., self.table_overhang());
        if offset != self.table_slide.offset {
            self.table_slide.offset = offset;
            self.close_context_menu(cx);
            cx.notify();
        }
    }

    /// Press on a table's header, which slides the table if it's dragged.
    pub(crate) fn grab_table(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.table_slide.dragged = false;
        self.table_slide.grab = (f32::from(position.x), self.table_slide.offset);
        if self.table_overhang() > 0. {
            self.begin_drag(SliderKind::Table, position, cx);
        }
    }

    pub(crate) fn scroll_handle_for(&self, target: ScrollTarget) -> ScrollHandle {
        let list = match target {
            ScrollTarget::Library => &self.library_scroll,
            ScrollTarget::Grid => &self.grid_scroll,
            ScrollTarget::Queue => &self.playlist_scroll,
            ScrollTarget::Picker => &self.picker_scroll,
            ScrollTarget::Credits => return self.credits_smooth.handle.clone(),
            ScrollTarget::Settings => return self.settings_smooth.handle.clone(),
            ScrollTarget::Stats => return self.stats_smooth.handle.clone(),
        };
        list.0.borrow().base_handle.clone()
    }

    fn smooth_for(&mut self, target: ScrollTarget) -> &mut SmoothScroll {
        match target {
            ScrollTarget::Library => &mut self.library_smooth,
            ScrollTarget::Grid => &mut self.grid_smooth,
            ScrollTarget::Queue => &mut self.playlist_smooth,
            ScrollTarget::Picker => &mut self.picker_smooth,
            ScrollTarget::Credits => &mut self.credits_smooth,
            ScrollTarget::Settings => &mut self.settings_smooth,
            ScrollTarget::Stats => &mut self.stats_smooth,
        }
    }

    /// Current scrollbar layout for a list, from its last laid-out bounds.
    pub(crate) fn scrollbar_geom(&self, target: ScrollTarget) -> Option<ScrollbarGeom> {
        let handle = self.scroll_handle_for(target);
        let bounds = handle.bounds();
        scrollbar_layout(
            f32::from(bounds.top()),
            f32::from(bounds.size.height),
            f32::from(handle.max_offset().y),
            -f32::from(handle.offset().y),
        )
    }

    /// Press on a scrollbar: grab the thumb where it was pressed, or, on the
    /// bare track, jump so the thumb centres under the pointer.
    pub(crate) fn begin_scrollbar_drag(
        &mut self,
        target: ScrollTarget,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(geom) = self.scrollbar_geom(target) else {
            return;
        };
        let y = f32::from(position.y);
        let thumb_abs = geom.track_top + geom.thumb_top;
        self.scrollbar_grab = if (thumb_abs..=thumb_abs + geom.thumb_h).contains(&y) {
            y - thumb_abs
        } else {
            geom.thumb_h / 2.
        };
        self.context_menu = None;
        self.dragging = Some(SliderKind::Scrollbar(target));
        self.update_drag(position, cx);
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let (Some(SliderKind::Seek), Some(fraction)) = (self.dragging, self.seek_preview.take())
        {
            self.seek_fraction(fraction, cx);
        }
        match self.dragging.take() {
            Some(SliderKind::Cover) => self.drop_cover(cx),
            Some(SliderKind::Player) => self.drop_player(cx),
            Some(SliderKind::Viewer) => self.drop_viewer(cx),
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_thumb_tracks_scroll_position_and_round_trips() {
        // 500px viewport over 2000px of content: thumb is a quarter of the track.
        let g = scrollbar_layout(100., 500., 1500., 0.).unwrap();
        assert_eq!(g.track_top, 104.);
        assert!((g.thumb_h - 492. * 0.25).abs() < 0.01);
        assert_eq!(g.thumb_top, 0.);
        let bottom = scrollbar_layout(100., 500., 1500., 1500.).unwrap();
        assert!((bottom.thumb_top + bottom.thumb_h - bottom.track_h).abs() < 0.01);
        // Dragging the thumb to where a scroll puts it gives that scroll back.
        let mid = scrollbar_layout(100., 500., 1500., 600.).unwrap();
        assert!((scroll_for_thumb(&mid, mid.thumb_top) - 600.).abs() < 0.5);
        // Dragging past either end clamps.
        assert_eq!(scroll_for_thumb(&mid, -50.), 0.);
        assert_eq!(scroll_for_thumb(&mid, 10_000.), 1500.);
    }

    #[test]
    fn scrollbar_hidden_or_floored_for_edge_cases() {
        assert!(
            scrollbar_layout(0., 500., 0., 0.).is_none(),
            "nothing to scroll"
        );
        // A huge list still gets a grabbable thumb.
        let g = scrollbar_layout(0., 500., 1_000_000., 0.).unwrap();
        assert_eq!(g.thumb_h, 36.);
    }

    #[test]
    fn autoscroll_only_in_edge_zones_and_ramps_up() {
        let (top, bottom) = (100., 600.);
        assert_eq!(autoscroll_velocity(350., top, bottom), 0.);
        let near_top = autoscroll_velocity(top + AUTOSCROLL_ZONE - 5., top, bottom);
        let near_bottom = autoscroll_velocity(bottom - AUTOSCROLL_ZONE + 5., top, bottom);
        assert!(near_top < 0. && near_top > -AUTOSCROLL_MAX_SPEED * 0.1);
        assert!(near_bottom > 0. && near_bottom < AUTOSCROLL_MAX_SPEED * 0.1);
        assert_eq!(autoscroll_velocity(top, top, bottom), -AUTOSCROLL_MAX_SPEED);
        assert_eq!(
            autoscroll_velocity(bottom + 200., top, bottom),
            AUTOSCROLL_MAX_SPEED
        );
        assert!(autoscroll_velocity(590., top, bottom) > autoscroll_velocity(570., top, bottom));
    }

    #[test]
    fn gap_is_nearest_row_boundary() {
        assert_eq!(gap_at(0., 50., 3), 0);
        assert_eq!(gap_at(24., 50., 3), 0);
        assert_eq!(gap_at(26., 50., 3), 1);
        assert_eq!(gap_at(140., 50., 3), 3);
        assert_eq!(gap_at(900., 50., 3), 3);
        assert_eq!(gap_at(-10., 50., 3), 0);
    }
}
