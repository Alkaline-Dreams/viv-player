//! Keep only recently drawn cover art decoded.
//!
//! GPUI decodes an `Arc<Image>` the first time it is drawn and keeps the
//! decoded pixels in its asset cache for the rest of the session. With a
//! large library that grows with every cover ever scrolled past (a 192px
//! thumbnail is ~144 KB decoded). Every cover is therefore drawn through
//! [`art`], which notes it; once per frame [`DecodedImages::collect`] keeps
//! the most recently drawn ones and asks GPUI to forget the rest. A forgotten
//! cover just decodes again (from the small JPEG still held in memory) if it
//! comes back on screen, and GPUI frees its texture once nothing holds it.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{App, Image, Img, Window, img};

/// How many decoded covers to keep. Comfortably more than fit on screen at
/// once (so nothing visible is ever dropped), ~25 MB at 192px.
pub const MAX_DECODED: usize = 180;

thread_local! {
    /// Covers drawn since the last [`DecodedImages::collect`].
    static DRAWN: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
    /// The same, for those drawn with [large_art] or about to be.
    static DRAWN_LARGE: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
}

/// An image element for cover art; use this instead of `img()` for any
/// `Arc<Image>` so its decoded copy can be freed when it goes unused.
pub fn art(image: Arc<Image>) -> Img {
    DRAWN.with(|d| d.borrow_mut().push(image.clone()));
    img(image)
}

/// Like [`art`], for a cover that fills the view. These take megabytes, so one
/// is forgotten as soon as it's off screen.
pub fn large_art(image: Arc<Image>) -> Img {
    DRAWN_LARGE.with(|d| d.borrow_mut().push(image.clone()));
    img(image)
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
}

impl DecodedImages {
    pub fn new(max: usize) -> Self {
        Self {
            tick: 0,
            max,
            recent: HashMap::new(),
            large: Vec::new(),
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

    /// Call once per frame, before drawing: forget decoded covers that
    /// haven't been drawn lately.
    pub fn collect(&mut self, cx: &mut App) {
        let drawn = DRAWN.with(|d| std::mem::take(&mut *d.borrow_mut()));
        for image in self.note_drawn(drawn) {
            image.remove_asset(cx);
        }
        let large = DRAWN_LARGE.with(RefCell::take);
        for gone in self.note_large(large) {
            gone.remove_asset(cx);
        }
    }

    /// Record the large covers the last frame used and return those to forget.
    fn note_large(&mut self, drawn: Vec<Arc<Image>>) -> Vec<Arc<Image>> {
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
}
