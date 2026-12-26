//! The window for choosing which part of an image a playlist or artist shows.
//! The image file stays as it is; the library remembers the part.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use gpui::{
    AnyElement, Bounds, Context, MouseButton, MouseDownEvent, ObjectFit, PinchEvent, Pixels, Point,
    RenderImage, ScrollEvent, SharedString, TouchPhase, Window, canvas, div, prelude::*, px, rgb,
};

use image::RgbaImage;

use crate::{
    app::{MusicPlayer, state::SliderKind},
    files::file_title,
    library::{CropSquare, CustomCover, ImageFilter, PlaylistCoverMode},
    tags::metadata::{self, CropSource},
    theme::{BG, ERROR, MUTED, PANEL, TRACK_BG, scaled, with_alpha},
    ui::{
        controls::{dialog_backdrop, dialog_card, page_bar, pill, row, toggle},
        decoded_images::{large_art, passing_art, prepare_large_art, render_image},
        dialogs::Dialog,
        widgets::{SLIDER_GRIP, action_btn, fraction_in, slider, touch_grip},
    },
};

/// The smallest part that can be chosen is this fraction of the largest one,
/// but at least [`SMALLEST_PX`].
const MOST_ZOOM: f32 = 8.;
const SMALLEST_PX: f32 = 16.;
/// How much a pixel of wheel movement zooms.
const WHEEL_ZOOM: f32 = 0.0025;
/// How tall each of the rows under the image is.
const CONTROL_ROW: f32 = 36.;

/// On a phone it's a page rather than a window.
const FULL_PAGE: bool = cfg!(target_os = "android");
/// What's around the image there: the bar at the top, and the controls below it,
/// or beside it on a phone held sideways.
const PAGE_BAR: f32 = 52.;
const CONTROLS_BELOW: f32 = 178.;
const CONTROLS_BESIDE: f32 = 320.;

/// Whose picture an image is for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PictureOf {
    Playlist(usize),
    /// By [`crate::library::artist_key_for`].
    Artist(String),
}

pub(crate) struct CropEditor {
    of: PictureOf,
    path: PathBuf,
    source: CropSource,
    part: Part,
    pub(crate) filter: ImageFilter,
    /// What's shown with hard pixels, and of which part and at what size.
    pixels: RefCell<Option<(PixelView, Arc<RenderImage>)>>,
    /// Where the image was grabbed, and the middle of the part back then.
    grab: (Point<Pixels>, (f32, f32)),
    /// Between two fingers, and whether the one that's left of them has yet to
    /// grab it again.
    pinch: Option<Point<Pixels>>,
    pinched: bool,
    /// Where the image is in the window.
    stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// How large the frame was last drawn.
    frame_px: Cell<f32>,
    zoom_bounds: Rc<Cell<Bounds<Pixels>>>,
    saving: bool,
    problem: Option<SharedString>,
}

/// Which pixels of an image fill a picture.
#[derive(Clone, Copy, PartialEq)]
struct PixelView {
    /// Where the picture's top left corner is in the image.
    corner: (f32, f32),
    /// How much of the image a pixel of the picture covers.
    step: f32,
    size: (u32, u32),
}

impl PixelView {
    fn draw(&self, full: &RgbaImage) -> RgbaImage {
        let at = |corner: f32, i: u32| (corner + (i as f32 + 0.5) * self.step).floor();
        RgbaImage::from_fn(self.size.0, self.size.1, |x, y| {
            let (x, y) = (at(self.corner.0, x), at(self.corner.1, y));
            if x < 0. || y < 0. {
                return image::Rgba([0; 4]);
            }
            full.get_pixel_checked(x as u32, y as u32)
                .copied()
                .unwrap_or(image::Rgba([0; 4]))
        })
    }
}

/// A square part of an image, in the image's pixels.
#[derive(Clone, Copy, Debug)]
struct Part {
    width: f32,
    height: f32,
    middle: (f32, f32),
    side: f32,
}

impl Part {
    fn new((width, height): (u32, u32), crop: Option<CropSquare>) -> Self {
        let crop = crop.map_or_else(
            || CropSquare::centered(width, height),
            |crop| crop.within(width, height),
        );
        let half = crop.side as f32 / 2.;
        Self {
            width: width as f32,
            height: height as f32,
            middle: (crop.x as f32 + half, crop.y as f32 + half),
            side: crop.side as f32,
        }
    }

    fn largest(&self) -> f32 {
        self.width.min(self.height)
    }

    fn smallest(&self) -> f32 {
        let largest = self.largest();
        (largest / MOST_ZOOM).max(SMALLEST_PX).min(largest)
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        let half = self.side / 2.;
        self.middle = (
            x.clamp(half, (self.width - half).max(half)),
            y.clamp(half, (self.height - half).max(half)),
        );
    }

    /// Zoom around something that's this far from the middle, in parts of the
    /// side, so that it stays there.
    fn resize_around(&mut self, side: f32, (x, y): (f32, f32)) {
        let before = self.side;
        self.side = side.clamp(self.smallest(), self.largest());
        let by = before - self.side;
        self.move_to((self.middle.0 + x * by, self.middle.1 + y * by));
    }

    fn resize(&mut self, side: f32) {
        self.side = side.clamp(self.smallest(), self.largest());
        self.move_to(self.middle);
    }

    /// 0 for the largest part up to 1 for the smallest.
    fn zoom(&self) -> f32 {
        let range = (self.largest() / self.smallest()).ln();
        if range > 0. {
            (self.largest() / self.side).ln() / range
        } else {
            0.
        }
    }

    fn set_zoom(&mut self, zoom: f32) {
        let range = (self.largest() / self.smallest()).ln();
        self.resize(self.largest() / (range * zoom.clamp(0., 1.)).exp());
    }

    /// `None` is the largest part from the middle, which is what's shown
    /// without any cropping.
    fn crop(&self) -> Option<CropSquare> {
        let (width, height) = (self.width as u32, self.height as u32);
        let side = self.side.round().max(1.);
        let crop = CropSquare {
            x: (self.middle.0 - side / 2.).round().max(0.) as u32,
            y: (self.middle.1 - side / 2.).round().max(0.) as u32,
            side: side as u32,
        }
        .within(width, height);
        (crop != CropSquare::centered(width, height)).then_some(crop)
    }
}

impl CropEditor {
    fn pixels_for(&self, view: PixelView) -> Arc<RenderImage> {
        let mut pixels = self.pixels.borrow_mut();
        if let Some((drawn, image)) = &*pixels
            && *drawn == view
        {
            return image.clone();
        }
        let image = render_image(view.draw(&self.source.full));
        *pixels = Some((view, image.clone()));
        image
    }
}

impl MusicPlayer {
    fn saved_picture(&self, of: &PictureOf) -> Option<CustomCover> {
        match of {
            PictureOf::Playlist(ix) => self.library_store.playlists.get(*ix)?.custom_cover(),
            PictureOf::Artist(key) => self.library_store.artist_pictures.get(key).cloned(),
        }
    }

    /// Open the window with the image already chosen, or ask for one.
    pub(crate) fn edit_picture(&mut self, of: PictureOf, cx: &mut Context<Self>) {
        match self.saved_picture(&of) {
            Some(cover) => self.open_crop_editor(of, cover, cx),
            None => self.prompt_picture(of, cx),
        }
    }

    /// Load an image and show the window. The picture only changes when the
    /// user saves.
    pub(crate) fn open_crop_editor(
        &mut self,
        of: PictureOf,
        cover: CustomCover,
        cx: &mut Context<Self>,
    ) {
        let CustomCover { path, crop, filter } = cover;
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::load_crop_source(&path) }
        });
        cx.spawn(async move |this, cx| {
            let source = task.await;
            this.update(cx, |this, cx| {
                cx.notify();
                if this.crop_editor.as_ref().is_some_and(|ed| ed.saving) {
                    return;
                }
                let Some(source) = source else {
                    let problem = SharedString::from("Couldn't load that image file.");
                    if let Some(ed) = &mut this.crop_editor {
                        ed.problem = Some(problem);
                        return;
                    }
                    this.notices.problem(problem);
                    // The image chosen before is gone, so ask for another.
                    if this.saved_picture(&of).is_some_and(|c| c.path == path) {
                        this.prompt_picture(of, cx);
                    }
                    return;
                };
                this.crop_editor = Some(CropEditor {
                    of,
                    path,
                    part: Part::new(source.size, crop),
                    source,
                    filter,
                    pixels: RefCell::default(),
                    grab: Default::default(),
                    pinch: None,
                    pinched: false,
                    stage_bounds: Rc::default(),
                    frame_px: Cell::new(1.),
                    zoom_bounds: Rc::default(),
                    saving: false,
                    problem: None,
                });
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_crop_editor(&mut self, cx: &mut Context<Self>) {
        if self.crop_editor.as_ref().is_some_and(|ed| !ed.saving) {
            self.dismiss(Dialog::Crop);
            cx.notify();
        }
    }

    pub(crate) fn save_crop(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.crop_editor.as_mut().filter(|ed| !ed.saving) else {
            return;
        };
        ed.saving = true;
        let of = ed.of.clone();
        let chosen = CustomCover {
            path: ed.path.clone(),
            crop: ed.part.crop(),
            filter: ed.filter,
        };
        let task = cx.background_executor().spawn({
            let chosen = chosen.clone();
            async move { metadata::load_custom_cover(&chosen) }
        });
        cx.spawn(async move |this, cx| {
            let cover = task.await;
            this.update(cx, |this, cx| {
                cx.notify();
                let Some(cover) = cover else {
                    if let Some(ed) = &mut this.crop_editor {
                        ed.saving = false;
                        ed.problem = Some("Couldn't load that image file.".into());
                    }
                    return;
                };
                this.dismiss(Dialog::Crop);
                match of {
                    PictureOf::Playlist(pl_ix) => {
                        if let Some(pl) = this.library_store.playlists.get_mut(pl_ix) {
                            pl.image_crop = chosen.crop;
                            pl.image_filter = chosen.filter;
                            let mode = PlaylistCoverMode::Image(chosen.path.clone());
                            this.custom_covers.insert(chosen, cover);
                            this.set_playlist_cover_mode(pl_ix, mode, cx);
                        }
                    }
                    PictureOf::Artist(key) => {
                        this.custom_covers.insert(chosen.clone(), cover);
                        this.set_artist_picture(&key, Some(chosen), cx);
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Follow the pointer while it moves the image or the zoom slider.
    fn grab_crop(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(ed) = &mut self.crop_editor {
            ed.grab = (position, ed.part.middle);
            ed.pinch = None;
            ed.pinched = false;
        }
        self.begin_drag(SliderKind::CropMove, position, cx);
    }

    pub(crate) fn drag_crop(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let dragging = self.dragging;
        let Some(ed) = self.crop_editor.as_mut().filter(|ed| !ed.saving) else {
            return;
        };
        if dragging == Some(SliderKind::CropZoom) {
            ed.part
                .set_zoom(fraction_in(ed.zoom_bounds.get(), position));
        } else if ed.pinch.is_some() {
            return;
        } else {
            if std::mem::take(&mut ed.pinched) {
                ed.grab = (position, ed.part.middle);
            }
            let (from, (x, y)) = ed.grab;
            let per_px = ed.part.side / ed.frame_px.get().max(1.);
            ed.part.move_to((
                x - f32::from(position.x - from.x) * per_px,
                y - f32::from(position.y - from.y) * per_px,
            ));
        }
        cx.notify();
    }

    fn pinch_crop(&mut self, ev: &PinchEvent, cx: &mut Context<Self>) {
        let Some(ed) = self.crop_editor.as_mut().filter(|ed| !ed.saving) else {
            return;
        };
        ed.pinched = true;
        if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            ed.pinch = None;
            return;
        }
        let before = ed.pinch.replace(ev.position).unwrap_or(ev.position);
        let frame = ed.frame_px.get().max(1.);
        let off = before - ed.stage_bounds.get().center();
        let off = (f32::from(off.x) / frame, f32::from(off.y) / frame);
        ed.part
            .resize_around(ed.part.side / (1. + ev.delta).max(0.1), off);
        let (by, per_px) = (ev.position - before, ed.part.side / frame);
        let (x, y) = ed.part.middle;
        ed.part
            .move_to((x - f32::from(by.x) * per_px, y - f32::from(by.y) * per_px));
        cx.notify();
    }

    pub(crate) fn render_crop_editor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ed = self.crop_editor.as_ref()?;
        let part = &ed.part;

        let view = window.viewport_size();
        let sideways = self.window_width > self.window_height;
        let (stage_w, stage_h) = match (FULL_PAGE, sideways) {
            (false, _) => (
                scaled(520.).min(f32::from(view.width) * 0.9),
                scaled(400.)
                    .min(f32::from(view.height) - scaled(296.))
                    .max(120.),
            ),
            (true, false) => (
                self.window_width,
                (self.window_height - scaled(PAGE_BAR + CONTROLS_BELOW)).max(120.),
            ),
            (true, true) => (
                (self.window_width - scaled(CONTROLS_BESIDE)).max(160.),
                (self.window_height - scaled(PAGE_BAR)).max(120.),
            ),
        };
        let around = scaled(if FULL_PAGE { 40. } else { 56. });
        let frame = (stage_h.min(stage_w) - around).round();
        let (side_w, side_h) = ((stage_w - frame) / 2., (stage_h - frame) / 2.);
        ed.frame_px.set(frame);

        let scale = frame / part.side;
        let (shown_w, shown_h) = (part.width * scale, part.height * scale);
        let picture = match ed.filter {
            ImageFilter::Smooth => {
                preview_for(&ed.source.previews, shown_w.max(shown_h), window, cx).map(|preview| {
                    large_art(preview)
                        .absolute()
                        .left(px(stage_w / 2. - part.middle.0 * scale))
                        .top(px(stage_h / 2. - part.middle.1 * scale))
                        .w(px(shown_w))
                        .h(px(shown_h))
                        .object_fit(ObjectFit::Fill)
                })
            }
            ImageFilter::Nearest => {
                let dpi = window.scale_factor();
                let view = PixelView {
                    corner: (
                        part.middle.0 - stage_w / 2. / scale,
                        part.middle.1 - stage_h / 2. / scale,
                    ),
                    step: 1. / (scale * dpi),
                    size: (
                        (stage_w * dpi).round() as u32,
                        (stage_h * dpi).round() as u32,
                    ),
                };
                Some(
                    passing_art(ed.pixels_for(view))
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
            }
        };
        let shade = || div().absolute().bg(with_alpha(BG, 0.72));
        let moving = self.dragging == Some(SliderKind::CropMove);
        let stage = div()
            .id("crop-stage")
            .relative()
            .w(px(stage_w))
            .h(px(stage_h))
            .flex_none()
            .overflow_hidden()
            .bg(rgb(BG))
            .map(|d| {
                if moving {
                    d.cursor_grabbing()
                } else {
                    d.cursor_grab()
                }
            })
            .children(picture)
            .child(shade().top_0().left_0().w_full().h(px(side_h)))
            .child(shade().bottom_0().left_0().w_full().h(px(side_h)))
            .child(shade().top(px(side_h)).left_0().w(px(side_w)).h(px(frame)))
            .child(shade().top(px(side_h)).right_0().w(px(side_w)).h(px(frame)))
            .child(
                div()
                    .absolute()
                    .top(px(side_h))
                    .left(px(side_w))
                    .size(px(frame))
                    .border_1()
                    .border_color(with_alpha(0xffffff, 0.9)),
            )
            .child({
                let place = ed.stage_bounds.clone();
                canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .size_full()
            })
            .child(touch_grip(0., Self::grab_crop, cx))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                this.pinch_crop(ev, cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.grab_crop(ev.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let by = f32::from(ev.delta.pixel_delta(px(16.)).y);
                if let Some(ed) = this.crop_editor.as_mut().filter(|ed| !ed.saving) {
                    ed.part.resize(ed.part.side / (by * WHEEL_ZOOM).exp());
                    // A drag goes on from here.
                    ed.grab.1 = ed.part.middle;
                    this.dragging = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }));

        let can_zoom = part.largest() > part.smallest();
        let zoom = div()
            .flex()
            .items_center()
            .h(px(scaled(CONTROL_ROW)))
            .text_sm()
            .child(
                div()
                    .flex_none()
                    .w(px(scaled(if FULL_PAGE { 72. } else { 140. })))
                    .child("Zoom"),
            )
            .child(
                slider(
                    "crop-zoom",
                    part.zoom(),
                    5.,
                    can_zoom,
                    self.dragging == Some(SliderKind::CropZoom),
                    rgb(TRACK_BG).into(),
                    ed.zoom_bounds.clone(),
                )
                .flex_1()
                .when(can_zoom, |d| {
                    d.child(touch_grip(
                        SLIDER_GRIP,
                        |this, at, cx| this.begin_drag(SliderKind::CropZoom, at, cx),
                        cx,
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.begin_drag(SliderKind::CropZoom, ev.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                }),
            );
        let smoothing = toggle("crop-smoothing", ed.filter == ImageFilter::Smooth).on_click(
            cx.listener(|this, _, _, cx| {
                if let Some(ed) = this.crop_editor.as_mut().filter(|ed| !ed.saving) {
                    ed.filter = match ed.filter {
                        ImageFilter::Smooth => ImageFilter::Nearest,
                        ImageFilter::Nearest => ImageFilter::Smooth,
                    };
                    cx.notify();
                }
            }),
        );
        let controls = div()
            .px_5()
            .pt_4()
            .child(zoom)
            .child(row("Image smoothing", smoothing).h(px(scaled(CONTROL_ROW))));

        let save = action_btn("crop-save", None, "Save", true)
            .when(ed.saving, |d| d.opacity(0.45))
            .on_click(cx.listener(|this, _, _, cx| this.save_crop(cx)));
        let new_image =
            pill("crop-new-image", "New image…", false).on_click(cx.listener(|this, _, _, cx| {
                if let Some(ed) = this.crop_editor.as_ref().filter(|ed| !ed.saving) {
                    this.prompt_picture(ed.of.clone(), cx);
                }
            }));

        // A playlist's goes away by picking another kind of cover.
        let remove = match &ed.of {
            PictureOf::Artist(key) if self.library_store.artist_pictures.contains_key(key) => {
                let key = key.clone();
                Some(pill("crop-remove", "Remove", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.crop_editor.as_ref().is_some_and(|ed| !ed.saving) {
                            this.dismiss(Dialog::Crop);
                            this.set_artist_picture(&key, None, cx);
                        }
                    },
                )))
            }
            _ => None,
        };

        if FULL_PAGE {
            let line = file_title(&ed.path).into();
            let bar = page_bar(
                "crop-back",
                "Edit image",
                Some(line),
                Self::close_crop_editor,
                cx,
            );
            let problem = ed.problem.clone().map(|problem| {
                div()
                    .px_4()
                    .py_2()
                    .bg(rgb(PANEL))
                    .text_sm()
                    .text_color(rgb(ERROR))
                    .child(problem)
            });
            let controls = div()
                .flex_none()
                .map(|d| {
                    if sideways {
                        d.w(px(scaled(CONTROLS_BESIDE)))
                    } else {
                        d.w_full()
                    }
                })
                .child(controls)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .px_5()
                        .pt_3()
                        .child(new_image.flex_1())
                        .children(remove.map(gpui::Styled::flex_1)),
                );
            let page = div()
                .id("crop-page")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(bar.child(save))
                .children(problem)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .flex()
                        .when(!sideways, gpui::Styled::flex_col)
                        .child(stage)
                        .child(controls),
                );
            return Some(self.place_page(Dialog::Crop, page));
        }

        let footer = div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(ERROR))
                    .children(ed.problem.clone()),
            )
            .child(
                action_btn("crop-cancel", None, "Cancel", false)
                    .flex_none()
                    .on_click(cx.listener(|this, _, _, cx| this.close_crop_editor(cx))),
            )
            .child(save);

        let card = dialog_card("crop-card", |_, _| {}, cx)
            .child(
                div()
                    .w(px(stage_w))
                    .px_5()
                    .py_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Edit image"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(file_title(&ed.path)),
                            ),
                    )
                    .children(remove)
                    .child(new_image),
            )
            .child(stage)
            .child(controls)
            .child(footer);

        let backdrop = dialog_backdrop("crop-backdrop", Self::close_crop_editor, cx);
        Some(self.place_dialog(Dialog::Crop, backdrop, card))
    }
}

/// The smallest copy of the image that's sharp at `shown_px`. Until that one is
/// decoded, the largest smaller one that is. Those are kept ready, so there's
/// always something to show after zooming out; larger ones aren't, as they take
/// the most memory.
pub(super) fn preview_for(
    previews: &[(u32, Arc<gpui::Image>)],
    shown_px: f32,
    window: &mut Window,
    cx: &mut Context<MusicPlayer>,
) -> Option<Arc<gpui::Image>> {
    let wanted = shown_px * window.scale_factor();
    // Largest first.
    let sharp = previews
        .iter()
        .rposition(|(longest, _)| *longest as f32 >= wanted)
        .unwrap_or(0);
    let mut best = None;
    for (_, image) in &previews[sharp..] {
        if prepare_large_art(image, window, cx) && best.is_none() {
            best = Some(image.clone());
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_image_is_not_cropped() {
        for size in [(800, 600), (601, 1000), (500, 500), (30, 20)] {
            assert_eq!(Part::new(size, None).crop(), None, "{size:?}");
        }
    }

    #[test]
    fn a_saved_crop_opens_the_same() {
        let crop = CropSquare {
            x: 13,
            y: 41,
            side: 333,
        };
        assert_eq!(Part::new((801, 600), Some(crop)).crop(), Some(crop));
    }

    #[test]
    fn the_part_never_leaves_the_image() {
        let mut part = Part::new((800, 600), None);
        part.move_to((-500., 9000.));
        assert_eq!(part.middle, (300., 300.));
        part.set_zoom(1.);
        assert_eq!(part.side, 75.);
        part.move_to((9000., 9000.));
        let crop = part.crop().unwrap();
        assert_eq!((crop.x + crop.side, crop.y + crop.side), (800, 600));
        // Zooming out from a corner pushes it back inside.
        part.set_zoom(0.);
        assert_eq!(part.middle, (500., 300.));
    }

    #[test]
    fn what_is_between_two_fingers_stays_there() {
        let mut part = Part::new((800, 600), None);
        part.resize_around(300., (0., 0.));
        let at = (0.25, -0.1);
        let spot = |part: &Part| {
            (
                part.middle.0 + at.0 * part.side,
                part.middle.1 + at.1 * part.side,
            )
        };
        let before = spot(&part);
        part.resize_around(200., at);
        let after = spot(&part);
        assert_eq!(part.side, 200.);
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
    }

    #[test]
    fn the_pixel_view_lines_up_with_the_image() {
        let full = RgbaImage::from_fn(4, 4, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        // Two pixels outside on the left and top, at three times the size.
        let view = PixelView {
            corner: (-2., -2.),
            step: 1. / 3.,
            size: (24, 24),
        };
        let drawn = view.draw(&full);
        assert_eq!(drawn.get_pixel(5, 10).0[3], 0);
        assert_eq!(drawn.get_pixel(6, 6).0, [0, 0, 0, 255]);
        assert_eq!(drawn.get_pixel(17, 11).0, [3, 1, 0, 255]);
        assert_eq!(drawn.get_pixel(18, 11).0[3], 0);
    }

    #[test]
    fn zoom_round_trips_and_small_images_have_none() {
        let mut part = Part::new((800, 600), None);
        part.set_zoom(0.4);
        assert!((part.zoom() - 0.4).abs() < 1e-4);
        let mut tiny = Part::new((16, 12), None);
        tiny.set_zoom(1.);
        assert_eq!((tiny.zoom(), tiny.side), (0., 12.));
    }
}
