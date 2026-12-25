//! Keep only recently drawn cover art decoded, and smoothly downscale covers
//! to match their on-screen pixel size without blocking the UI thread.
//!
//! GPUI decodes an `Arc<Image>` into a single-mip GPU texture and keeps it in
//! its asset cache for the rest of the session. Downscaling a 1000px or 256px
//! cover by more than 2× without mipmaps causes aliasing, and a large library
//! would keep every scrolled cover resident. Every cover is therefore drawn
//! through [`art`], [`art_at`], [`large_art`], or [`large_art_at`], and once
//! per frame [`DecodedImages::collect`] keeps the most recently drawn ones and
//! drops the rest.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::Cursor,
    sync::Arc,
};

use gpui::{App, Context, Image, ImageFormat, Img, RenderImage, Window, img};
use image::{Frame, ImageDecoder, ImageReader, RgbaImage, imageops::FilterType};

use crate::{
    library::ImageFilter,
    tags::{metadata::LARGE_COVER_PX, scale},
    ui::cover_shadow::{Reach, draw_shadow},
};

/// How many decoded covers to keep. Comfortably more than fit on screen at
/// once (so nothing visible is ever dropped), ~70 MB at 320px.
pub const MAX_DECODED: usize = 180;

/// What's made of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Made {
    /// Itself, this many pixels wide.
    Scaled(u32, ImageFilter),
    /// The shadow of what can be seen of it: see [`draw_shadow`].
    Shadow { reach: Reach, whole: bool },
}

/// An image, and what's made of it.
type SmoothKey = (u64, Made);
type ResampleJob = (SmoothKey, Arc<Image>);

#[derive(Clone)]
enum SmoothSlot {
    /// Already at or smaller than the display bucket: native bilinear scaling
    /// is already smooth for 1:1 and upscaling. For a shadow, none of the image
    /// is see-through.
    Passthrough,
    /// Queued for background Lanczos3 resampling; draw native image meanwhile.
    Pending,
    /// Smoothly downscaled (area-averaged + Lanczos3) BGRA image for GPUI.
    Scaled(Arc<RenderImage>),
}

thread_local! {
    /// Current window display scale factor (updated each frame in `collect`).
    static SCALE_FACTOR: Cell<f32> = const { Cell::new(1.0) };
    /// Covers drawn since the last [`DecodedImages::collect`].
    static DRAWN: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
    /// The same, for those drawn with [`large_art`] or about to be.
    static DRAWN_LARGE: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
    /// Cached rescaled covers.
    static SMOOTH_CACHE: RefCell<HashMap<SmoothKey, SmoothSlot>> = RefCell::new(HashMap::new());
    /// Small smooth covers drawn since the last [`DecodedImages::collect`].
    static DRAWN_SMOOTH: RefCell<Vec<SmoothKey>> = const { RefCell::new(Vec::new()) };
    /// Large smooth covers drawn since the last [`DecodedImages::collect`].
    static DRAWN_SMOOTH_LARGE: RefCell<Vec<SmoothKey>> = const { RefCell::new(Vec::new()) };
    /// Images drawn with [`passing_art`] since then.
    static DRAWN_PASSING: RefCell<Vec<Arc<RenderImage>>> = const { RefCell::new(Vec::new()) };
    /// Cache misses waiting to be dispatched to the background executor.
    static TO_RESAMPLE: RefCell<Vec<ResampleJob>> = const { RefCell::new(Vec::new()) };
}

/// Quantize a logical display size into a physical pixel bucket so bilinear
/// sampling stays within ~0.88–1.0× (Nyquist-safe, zero aliasing) without
/// re-resampling on every single pixel during window resize.
fn bucket_px(logical_px: f32, scale_factor: f32) -> u32 {
    let raw = (logical_px * scale_factor).ceil().max(16.) as u32;
    if raw <= 128 {
        raw.div_ceil(16) * 16
    } else if raw <= 256 {
        raw.div_ceil(32) * 32
    } else {
        (raw.div_ceil(64) * 64).min(LARGE_COVER_PX)
    }
}

/// An image's width and height, from its header alone (microseconds, no pixel
/// decoding).
pub fn header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// Whether parts of an image could be see-through, from its header alone.
fn has_alpha(bytes: &[u8]) -> bool {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .is_some_and(|decoder| decoder.color_type().has_alpha())
}

fn make_copy(bytes: &[u8], copy: Made) -> SmoothSlot {
    let Ok(decoded) = image::load_from_memory(bytes) else {
        return SmoothSlot::Passthrough;
    };
    let (target, filter) = match copy {
        Made::Scaled(target, filter) => (target, filter),
        Made::Shadow { reach, whole } => {
            return draw_shadow(&decoded, reach, whole).map_or(SmoothSlot::Passthrough, |shadow| {
                SmoothSlot::Scaled(render_image(shadow))
            });
        }
    };
    if filter == ImageFilter::Nearest {
        let scaled = decoded.resize(target, target, FilterType::Nearest);
        return SmoothSlot::Scaled(render_image(scaled.into_rgba8()));
    }
    let max_dim = decoded.width().max(decoded.height());
    if max_dim <= target {
        return SmoothSlot::Passthrough;
    }
    let scaled = scale::smooth_within(&decoded, target);
    SmoothSlot::Scaled(render_image(scaled.into_rgba8()))
}

pub fn render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    // GPUI's RenderImage expects BGRA byte order.
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(rgba)]))
}

/// The cached copy of a cover at a size, which is made if there's none yet.
fn scaled_copy(
    image: &Arc<Image>,
    logical_px: f32,
    filter: ImageFilter,
    large: bool,
) -> SmoothSlot {
    let scale = SCALE_FACTOR.with(Cell::get);
    let bucket = match filter {
        ImageFilter::Smooth => bucket_px(logical_px, scale),
        // Any more scaling on the way to the screen would blur it.
        ImageFilter::Nearest => (logical_px * scale).round().max(1.) as u32,
    };
    // Header-only dimension check avoids decoding passthrough covers.
    let fine_as_it_is = || {
        filter == ImageFilter::Smooth
            && header_size(&image.bytes).is_some_and(|(w, h)| w.max(h) <= bucket)
    };
    cached_copy(image, Made::Scaled(bucket, filter), fine_as_it_is, large)
}

/// The cached copy of an image, which is made if there's none yet, unless
/// there's nothing to do.
fn cached_copy(
    image: &Arc<Image>,
    copy: Made,
    nothing_to_do: impl FnOnce() -> bool,
    large: bool,
) -> SmoothSlot {
    let key = (image.id, copy);
    let slot = SMOOTH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(existing) = cache.get(&key) {
            return existing.clone();
        }
        if nothing_to_do() {
            cache.insert(key, SmoothSlot::Passthrough);
            return SmoothSlot::Passthrough;
        }
        cache.insert(key, SmoothSlot::Pending);
        TO_RESAMPLE.with(|q| q.borrow_mut().push((key, image.clone())));
        SmoothSlot::Pending
    });

    if !matches!(slot, SmoothSlot::Passthrough) {
        if large {
            DRAWN_SMOOTH_LARGE.with(|d| d.borrow_mut().push(key));
        } else {
            DRAWN_SMOOTH.with(|d| d.borrow_mut().push(key));
        }
    }
    slot
}

fn art_scaled(image: Arc<Image>, logical_px: f32, filter: ImageFilter, large: bool) -> Img {
    // Keep animated GIFs on the native path so they continue animating.
    if image.format == ImageFormat::Gif {
        return if large { large_art(image) } else { art(image) };
    }
    match scaled_copy(&image, logical_px, filter, large) {
        SmoothSlot::Scaled(render_img) => img(render_img),
        SmoothSlot::Passthrough => {
            if large {
                large_art(image)
            } else {
                art(image)
            }
        }
        // Only drawn for 1-2 frames while background resampling runs: track as
        // transient (`large_art`) so GPUI drops the native decoded texture as
        // soon as `SmoothSlot::Scaled` replaces it instead of pinning up to
        // `MAX_DECODED` dead full-res textures in `recent`.
        SmoothSlot::Pending => large_art(image),
    }
}

/// Whether a small cover could have see-through parts. They're only kept as PNG
/// if they do.
pub fn may_be_see_through(cover: &Arc<Image>) -> bool {
    cover.format != ImageFormat::Jpeg
}

/// What's known of the shadow of an image.
pub enum Outline {
    /// It's that of a rectangle.
    Solid,
    /// This one, which reaches that far.
    Drawn(Arc<RenderImage>, Reach),
    /// Still being found out.
    Unknown,
}

/// The shadow of what can be seen of an image, drawn in the background.
pub fn outline_shadow(image: &Arc<Image>, reach: Reach, whole: bool) -> Outline {
    let copy = Made::Shadow { reach, whole };
    match cached_copy(image, copy, || !has_alpha(&image.bytes), false) {
        SmoothSlot::Passthrough => Outline::Solid,
        SmoothSlot::Scaled(shadow) => Outline::Drawn(shadow, reach),
        // The one for the size it had just before will do until then.
        SmoothSlot::Pending => SMOOTH_CACHE.with(|cache| {
            let cache = cache.borrow();
            let other = cache.iter().find_map(|(key, slot)| match (key, slot) {
                ((id, Made::Shadow { reach, whole: w }), SmoothSlot::Scaled(shadow))
                    if *id == image.id && *w == whole =>
                {
                    Some((*key, *reach, shadow.clone()))
                }
                _ => None,
            });
            other.map_or(Outline::Unknown, |(key, reach, shadow)| {
                DRAWN_SMOOTH.with(|d| d.borrow_mut().push(key));
                Outline::Drawn(shadow, reach)
            })
        }),
    }
}

/// An image element for cover art; use this instead of `img()` for any
/// `Arc<Image>` so its decoded copy can be freed when it goes unused.
pub fn art(image: Arc<Image>) -> Img {
    DRAWN.with(|d| d.borrow_mut().push(image.clone()));
    img(image)
}

/// Like [`art`], smoothly downscaled to fit `logical_px` (taking display DPI
/// into account) so covers don't alias when shrunk below half their source size.
pub fn art_at(image: Arc<Image>, logical_px: f32) -> Img {
    art_scaled(image, logical_px, ImageFilter::Smooth, false)
}

/// Like [`art_at`], but nothing until the cover is scaled down. For many covers
/// that show up at once, which would all be decoded in full until then.
pub fn art_once_scaled(image: Arc<Image>, logical_px: f32) -> Option<Img> {
    if image.format != ImageFormat::Gif {
        let copy = scaled_copy(&image, logical_px, ImageFilter::Smooth, false);
        if matches!(copy, SmoothSlot::Pending) {
            return None;
        }
    }
    Some(art_at(image, logical_px))
}

/// Like [`art_at`], with hard edges between the image's pixels.
pub fn pixel_art_at(image: Arc<Image>, logical_px: f32) -> Img {
    art_scaled(image, logical_px, ImageFilter::Nearest, false)
}

/// An image that's forgotten as soon as a frame doesn't draw it.
pub fn passing_art(image: Arc<RenderImage>) -> Img {
    DRAWN_PASSING.with(|d| d.borrow_mut().push(image.clone()));
    img(image)
}

/// Like [`art`], for a cover that fills the view. These take megabytes, so one
/// is forgotten as soon as it's off screen.
pub fn large_art(image: Arc<Image>) -> Img {
    DRAWN_LARGE.with(|d| d.borrow_mut().push(image.clone()));
    img(image)
}

/// Like [`large_art`], smoothly downscaled to fit `logical_px` (taking display
/// DPI into account) and freed as soon as it leaves the screen or resizes.
///
/// With `at_once`, a cover that hasn't been drawn at this size yet is decoded
/// here instead of showing up some frames later. That takes a few frames' time,
/// so it's only for a view that would otherwise open without its cover.
pub fn large_art_at(image: Arc<Image>, logical_px: f32, at_once: bool) -> Img {
    if at_once && image.format != ImageFormat::Gif {
        let bucket = bucket_px(logical_px, SCALE_FACTOR.with(Cell::get));
        let key = (image.id, Made::Scaled(bucket, ImageFilter::Smooth));
        SMOOTH_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if !matches!(cache.get(&key), Some(SmoothSlot::Scaled(_))) {
                cache.insert(key, decode_at(&image.bytes, bucket));
            }
        });
    }
    art_scaled(image, logical_px, ImageFilter::Smooth, true)
}

/// The image at most `target` pixels wide, ready to be drawn.
fn decode_at(bytes: &[u8], target: u32) -> SmoothSlot {
    let Ok(decoded) = image::load_from_memory(bytes) else {
        return SmoothSlot::Passthrough;
    };
    let max_dim = decoded.width().max(decoded.height());
    let ready = if max_dim <= target {
        decoded
    } else {
        scale::smooth_within(&decoded, target)
    };
    SmoothSlot::Scaled(render_image(ready.into_rgba8()))
}

/// Have a cover ready for [`large_art_at`] to draw at this size, which would
/// otherwise leave it out for some frames at first. For each frame until then.
pub fn keep_large_art_at(image: &Arc<Image>, logical_px: f32, window: &mut Window, cx: &mut App) {
    let native = image.format == ImageFormat::Gif
        || matches!(
            scaled_copy(image, logical_px, ImageFilter::Smooth, true),
            SmoothSlot::Passthrough
        );
    if native {
        prepare_large_art(image, window, cx);
    }
}

/// Decode a cover that [`large_art`] will draw soon. Returns whether it's
/// done; until then it would draw as nothing.
pub fn prepare_large_art(image: &Arc<Image>, window: &mut Window, cx: &mut App) -> bool {
    DRAWN_LARGE.with(|d| d.borrow_mut().push(image.clone()));
    image.clone().use_render_image(window, cx).is_some()
}

/// Least-recently-drawn tracking of decoded covers.
pub struct DecodedImages {
    tick: u64,
    max: usize,
    /// Image id -> (the image, tick it was last drawn).
    recent: HashMap<u64, (Arc<Image>, u64)>,
    /// The large covers on screen.
    large: Vec<Arc<Image>>,
    /// Smoothly scaled small covers, and shadows -> tick last drawn.
    smooth_recent: HashMap<SmoothKey, u64>,
    /// Smoothly scaled large covers currently on screen.
    smooth_large: Vec<SmoothKey>,
    /// Images last drawn with [`passing_art`].
    passing: Vec<Arc<RenderImage>>,
}

impl DecodedImages {
    pub fn new(max: usize) -> Self {
        Self {
            tick: 0,
            max,
            recent: HashMap::new(),
            large: Vec::new(),
            smooth_recent: HashMap::new(),
            smooth_large: Vec::new(),
            passing: Vec::new(),
        }
    }

    /// Record what the last frame drew and return the covers to forget,
    /// oldest first, keeping at most `max`.
    fn note_drawn(&mut self, drawn: Vec<Arc<Image>>) -> Vec<Arc<Image>> {
        if drawn.is_empty() && self.recent.len() <= self.max {
            return Vec::new();
        }
        self.tick += 1;
        for image in drawn {
            self.recent.insert(image.id, (image, self.tick));
        }
        if self.recent.len() <= self.max {
            return Vec::new();
        }
        let mut by_age: Vec<(u64, u64)> =
            self.recent.iter().map(|(&id, (_, t))| (*t, id)).collect();
        by_age.sort_unstable();
        let excess = self.recent.len() - self.max;
        by_age
            .into_iter()
            .take(excess)
            .filter_map(|(_, id)| self.recent.remove(&id).map(|(image, _)| image))
            .collect()
    }

    fn note_smooth(&mut self, drawn: Vec<SmoothKey>) -> Vec<SmoothKey> {
        if drawn.is_empty() && self.smooth_recent.len() <= self.max {
            return Vec::new();
        }
        self.tick += 1;
        for key in drawn {
            self.smooth_recent.insert(key, self.tick);
        }
        if self.smooth_recent.len() <= self.max {
            return Vec::new();
        }
        let mut by_age: Vec<(u64, SmoothKey)> = self
            .smooth_recent
            .iter()
            .map(|(&key, &t)| (t, key))
            .collect();
        by_age.sort_unstable_by_key(|&(t, _)| t);
        let excess = self.smooth_recent.len() - self.max;
        by_age
            .into_iter()
            .take(excess)
            .filter_map(|(_, key)| {
                self.smooth_recent.remove(&key)?;
                (!self.smooth_large.contains(&key)).then_some(key)
            })
            .collect()
    }

    fn note_smooth_large(&mut self, drawn: Vec<SmoothKey>) -> Vec<SmoothKey> {
        let mut gone = std::mem::replace(&mut self.smooth_large, drawn);
        gone.retain(|key| {
            !self.smooth_large.contains(key) && !self.smooth_recent.contains_key(key)
        });
        gone
    }

    /// Dispatch any pending smooth-resampling jobs to the background executor
    /// and notify the view once they complete. Zero-cost when the queue is empty.
    pub fn dispatch_pending<T: 'static>(&self, cx: &mut Context<T>) {
        let jobs = TO_RESAMPLE.with(|q| {
            let mut q = q.borrow_mut();
            if q.is_empty() {
                Vec::new()
            } else {
                std::mem::take(&mut *q)
            }
        });
        if jobs.is_empty() {
            return;
        }
        let bg = cx.background_executor();
        // Split larger batches across up to 4 background workers so album and
        // artist grids finish Lanczos3 resampling in parallel.
        let workers = if jobs.len() >= 4 {
            std::thread::available_parallelism()
                .map_or(2, std::num::NonZero::get)
                .clamp(1, 4)
                .min(jobs.len())
        } else {
            1
        };
        let tasks: Vec<_> = if workers == 1 {
            vec![bg.spawn(async move {
                jobs.into_iter()
                    .map(|(key, image)| (key, make_copy(&image.bytes, key.1)))
                    .collect::<Vec<_>>()
            })]
        } else {
            let mut buckets: Vec<Vec<ResampleJob>> = (0..workers).map(|_| Vec::new()).collect();
            for (i, job) in jobs.into_iter().enumerate() {
                buckets[i % workers].push(job);
            }
            buckets
                .into_iter()
                .map(|chunk| {
                    bg.spawn(async move {
                        chunk
                            .into_iter()
                            .map(|(key, image)| (key, make_copy(&image.bytes, key.1)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect()
        };
        cx.spawn(async move |this, cx| {
            let mut results = Vec::new();
            for task in tasks {
                results.extend(task.await);
            }
            this.update(cx, |_, cx| {
                let mut updated = false;
                SMOOTH_CACHE.with(|cache| {
                    let mut cache = cache.borrow_mut();
                    for (key, slot) in results {
                        // Only populate if the slot is still Pending (not evicted).
                        if matches!(cache.get(&key), Some(SmoothSlot::Pending)) {
                            cache.insert(key, slot);
                            updated = true;
                        }
                    }
                });
                if updated {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Call once per frame, before drawing: forget decoded covers that
    /// haven't been drawn lately and update the display scale factor.
    pub fn collect(&mut self, window: &mut Window, cx: &mut App) {
        SCALE_FACTOR.with(|s| s.set(window.scale_factor()));

        let drawn = DRAWN.with(|d| std::mem::take(&mut *d.borrow_mut()));
        let large = DRAWN_LARGE.with(RefCell::take);
        let evicted_recent = self.note_drawn(drawn);
        let evicted_large = self.note_large(large);
        for image in evicted_recent {
            if self.large.iter().all(|i| i.id != image.id) {
                image.remove_asset(cx);
            }
        }
        for gone in evicted_large {
            gone.remove_asset(cx);
        }

        let passing = DRAWN_PASSING.with(RefCell::take);
        for gone in std::mem::replace(&mut self.passing, passing) {
            if !self.passing.iter().any(|image| image.id == gone.id) {
                let _ = window.drop_image(gone);
            }
        }

        let smooth_drawn = DRAWN_SMOOTH.with(RefCell::take);
        let smooth_large = DRAWN_SMOOTH_LARGE.with(RefCell::take);
        let mut drop_keys = self.note_smooth(smooth_drawn);
        drop_keys.extend(self.note_smooth_large(smooth_large));
        if !drop_keys.is_empty() {
            let mut to_drop = Vec::new();
            SMOOTH_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                for key in drop_keys {
                    if let Some(SmoothSlot::Scaled(render_img)) = cache.remove(&key) {
                        to_drop.push(render_img);
                    }
                }
            });
            for render_img in to_drop {
                let _ = window.drop_image(render_img);
            }
        }
    }

    /// Record the large covers the last frame used and return those to forget.
    fn note_large(&mut self, mut drawn: Vec<Arc<Image>>) -> Vec<Arc<Image>> {
        let mut seen = Vec::with_capacity(drawn.len());
        drawn.retain(|img| {
            if seen.contains(&img.id) {
                false
            } else {
                seen.push(img.id);
                true
            }
        });
        let mut gone = std::mem::replace(&mut self.large, drawn);
        // A small cover can be the same image, and still in use elsewhere.
        gone.retain(|image| {
            self.large.iter().all(|i| i.id != image.id) && !self.recent.contains_key(&image.id)
        });
        gone
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.recent.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ImageFormat;

    fn image(n: u8) -> Arc<Image> {
        Arc::new(Image::from_bytes(ImageFormat::Png, vec![n, n, n]))
    }

    #[test]
    fn keeps_the_most_recently_drawn_and_forgets_the_oldest() {
        let imgs: Vec<_> = (0..6).map(image).collect();
        let mut d = DecodedImages::new(3);
        assert!(d.note_drawn(imgs[0..3].to_vec()).is_empty());
        // Image 0 is drawn again, so 1 and 2 are now the oldest.
        let forgotten = d.note_drawn(vec![imgs[0].clone(), imgs[3].clone(), imgs[4].clone()]);
        let ids: Vec<u64> = forgotten.iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&imgs[1].id) && ids.contains(&imgs[2].id));
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn redrawing_the_same_covers_forgets_nothing() {
        let imgs: Vec<_> = (0..3).map(image).collect();
        let mut d = DecodedImages::new(3);
        for _ in 0..10 {
            assert!(d.note_drawn(imgs.clone()).is_empty());
        }
        // Idle frames (nothing drawn) are free and forget nothing.
        assert!(d.note_drawn(Vec::new()).is_empty());
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn large_covers_are_forgotten_once_off_screen() {
        let mut d = DecodedImages::new(3);
        let mut forgotten = |drawn: &[u8]| -> Vec<u64> {
            let drawn = drawn.iter().map(|&n| image(n)).collect();
            d.note_large(drawn).iter().map(|i| i.id).collect()
        };
        assert!(forgotten(&[1]).is_empty());
        // The next one is decoded while the first is still showing.
        assert!(forgotten(&[1, 2]).is_empty());
        assert_eq!(forgotten(&[2]), [image(1).id]);
        assert_eq!(forgotten(&[]), [image(2).id]);
        assert!(forgotten(&[]).is_empty());
    }

    #[test]
    fn bucket_px_quantizes_without_overshooting_large_cover() {
        assert_eq!(bucket_px(48., 1.0), 48);
        assert_eq!(bucket_px(64., 1.25), 80);
        assert_eq!(bucket_px(200., 1.0), 224);
        assert_eq!(bucket_px(400., 1.0), 448);
        assert_eq!(bucket_px(950., 1.5), LARGE_COVER_PX);
    }

    #[test]
    fn smooth_large_covers_evict_when_resized_or_off_screen() {
        let mut d = DecodedImages::new(3);
        let key = |px| (1, Made::Scaled(px, ImageFilter::Smooth));
        assert!(d.note_smooth_large(vec![key(512)]).is_empty());
        // Resizing to a new bucket forgets the old bucket.
        assert_eq!(d.note_smooth_large(vec![key(576)]), vec![key(512)]);
        // Leaving full-screen forgets the active bucket.
        assert_eq!(d.note_smooth_large(Vec::new()), vec![key(576)]);
    }

    #[test]
    fn nearest_scaling_adds_no_colors() {
        let checks = RgbaImage::from_fn(5, 5, |x, y| {
            image::Rgba(if (x + y) % 2 == 0 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        });
        let mut png = Cursor::new(Vec::new());
        checks.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let colors = |filter| {
            let SmoothSlot::Scaled(scaled) = make_copy(png.get_ref(), Made::Scaled(3, filter))
            else {
                panic!("not scaled");
            };
            assert_eq!(scaled.size(0).width.0, 3);
            let pixels = scaled.as_bytes(0).unwrap().chunks(4);
            pixels.filter(|px| px[0] != 0 && px[2] != 0).count()
        };
        assert_eq!(colors(ImageFilter::Nearest), 0);
        assert!(colors(ImageFilter::Smooth) > 0);
    }
}
