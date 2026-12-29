//! Playlist icons, gradients and cover images, and artists' pictures.

use std::sync::Arc;

use gpui::{Context, Image, PathPromptOptions, Point, Window};

use crate::{
    app::{MusicPlayer, state::ActiveInput},
    library::{
        ArtistSummary, CustomCover, ImageFilter, PlaylistCoverMode, PlaylistGradient, PlaylistIcon,
        UserPlaylist,
    },
    settings::{self, palette},
    tags::metadata,
    ui::{
        color_picker::{ColorPickerState, ColorPickerTarget},
        crop_editor::PictureOf,
    },
};

impl MusicPlayer {
    /// Every image chosen for a playlist or an artist.
    fn chosen_covers(&self) -> impl Iterator<Item = CustomCover> {
        let playlists = self.library_store.playlists.iter();
        let artists = self.library_store.artist_pictures.values().cloned();
        playlists
            .filter_map(UserPlaylist::custom_cover)
            .chain(artists)
    }

    /// Drop cached images that no playlist or artist has any more.
    pub(crate) fn prune_custom_covers(&mut self) {
        if self.custom_covers.is_empty() {
            return;
        }
        let live: Vec<CustomCover> = self.chosen_covers().collect();
        self.custom_covers.retain(|cover, _| live.contains(cover));
    }

    pub(crate) fn preload_custom_covers(&mut self, cx: &mut Context<Self>) {
        let covers: Vec<CustomCover> = self
            .chosen_covers()
            .filter(|cover| !self.custom_covers.contains_key(cover))
            .collect();
        if covers.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            covers
                .into_iter()
                .filter_map(|cover| {
                    let img = metadata::load_custom_cover(&cover)?;
                    Some((cover, img))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            if loaded.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                this.custom_covers.extend(loaded);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_playlist_icon_picker(&mut self, pl_ix: usize, cx: &mut Context<Self>) {
        if self.picking_playlist_icon == Some(pl_ix) {
            self.picking_playlist_icon = None;
            if let Some(cp) = &self.color_picker
                && matches!(
                    cp.target,
                    ColorPickerTarget::PlaylistGradientStart(_)
                        | ColorPickerTarget::PlaylistGradientEnd(_)
                )
            {
                self.close_color_picker(cx);
                return;
            }
        } else if pl_ix < self.library_store.playlists.len() {
            self.picking_playlist_icon = Some(pl_ix);
            self.cover_smooth.handle.set_offset(Point::default());
            self.cover_smooth.sync();
        }
        cx.notify();
    }

    pub(crate) fn set_playlist_icon(
        &mut self,
        pl_ix: usize,
        icon: PlaylistIcon,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            pl.icon = icon;
            pl.cover_mode = PlaylistCoverMode::Icon;
            self.library_dirty = true;
            cx.notify();
        }
    }

    pub(crate) fn set_playlist_gradient(
        &mut self,
        pl_ix: usize,
        gradient: PlaylistGradient,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            pl.gradient = gradient;
            pl.cover_mode = PlaylistCoverMode::Icon;
            self.library_dirty = true;
            let p = palette();
            let (start, end) = gradient.stops(p.accent);
            if let Some(cp) = self.color_picker.as_mut() {
                match cp.target {
                    ColorPickerTarget::PlaylistGradientStart(ix) if ix == pl_ix => {
                        cp.set_rgb(start);
                    }
                    ColorPickerTarget::PlaylistGradientEnd(ix) if ix == pl_ix => {
                        cp.set_rgb(end);
                    }
                    _ => {}
                }
            }
            cx.notify();
        }
    }

    pub(crate) fn swap_playlist_gradient(&mut self, pl_ix: usize, cx: &mut Context<Self>) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            let p = palette();
            let (start, end) = pl.gradient.stops(p.accent);
            pl.gradient = PlaylistGradient::Custom {
                start: end,
                end: start,
            };
            pl.cover_mode = PlaylistCoverMode::Icon;
            self.library_dirty = true;
            if let Some(cp) = self.color_picker.as_mut() {
                match cp.target {
                    ColorPickerTarget::PlaylistGradientStart(ix) if ix == pl_ix => {
                        cp.set_rgb(end);
                    }
                    ColorPickerTarget::PlaylistGradientEnd(ix) if ix == pl_ix => {
                        cp.set_rgb(start);
                    }
                    _ => {}
                }
            }
            cx.notify();
        }
    }

    pub(crate) fn set_playlist_cover_mode(
        &mut self,
        pl_ix: usize,
        mode: PlaylistCoverMode,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            pl.cover_mode = mode;
            if pl.cover_mode != PlaylistCoverMode::Icon
                && let Some(cp) = &self.color_picker
                && matches!(
                    cp.target,
                    ColorPickerTarget::PlaylistGradientStart(_)
                        | ColorPickerTarget::PlaylistGradientEnd(_)
                )
            {
                self.color_picker = None;
                if self.active_input == Some(ActiveInput::ColorHex) {
                    self.active_input = None;
                }
            }
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            cx.notify();
        }
    }

    pub(crate) fn toggle_color_picker(
        &mut self,
        target: ColorPickerTarget,
        initial_rgb: u32,
        cx: &mut Context<Self>,
    ) {
        if self
            .color_picker
            .as_ref()
            .is_some_and(|p| p.target == target)
        {
            self.close_color_picker(cx);
            return;
        }
        if self.active_input == Some(ActiveInput::ColorHex) {
            self.active_input = None;
        }
        self.color_picker = Some(ColorPickerState::new(target, initial_rgb));
        if target == ColorPickerTarget::Accent {
            self.apply_color_to_target(target, initial_rgb, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn close_color_picker(&mut self, cx: &mut Context<Self>) {
        if self.active_input == Some(ActiveInput::ColorHex) {
            self.active_input = None;
        }
        if self.color_picker.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn focus_color_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.color_picker.is_some() {
            self.note_field_tap();
            self.active_input = Some(ActiveInput::ColorHex);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn apply_color_picker_rgb(&mut self, color: u32, cx: &mut Context<Self>) {
        if self.active_input == Some(ActiveInput::ColorHex) {
            self.active_input = None;
        }
        let Some(target) = self.color_picker.as_mut().map(|cp| {
            cp.set_rgb(color);
            cp.target
        }) else {
            return;
        };
        self.apply_color_to_target(target, color, cx);
    }

    pub(crate) fn apply_color_to_target(
        &mut self,
        target: ColorPickerTarget,
        color: u32,
        cx: &mut Context<Self>,
    ) {
        let c = color & 0x00ff_ffff;
        match target {
            ColorPickerTarget::Accent => {
                self.settings.custom_accent = c;
                self.settings.accent = settings::Accent::Custom(c);
                settings::set_accent(self.settings.accent);
                cx.notify();
            }
            ColorPickerTarget::PlaylistGradientStart(pl_ix)
            | ColorPickerTarget::PlaylistGradientEnd(pl_ix) => {
                if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
                    let p = palette();
                    let (cur_start, cur_end) = pl.gradient.stops(p.accent);
                    let (start, end) = match target {
                        ColorPickerTarget::PlaylistGradientStart(_) => (c, cur_end),
                        ColorPickerTarget::PlaylistGradientEnd(_) => (cur_start, c),
                        ColorPickerTarget::Accent => unreachable!(),
                    };
                    pl.gradient = PlaylistGradient::Custom { start, end };
                    pl.cover_mode = PlaylistCoverMode::Icon;
                    self.library_dirty = true;
                    cx.notify();
                }
            }
        }
    }

    /// What an artist is shown with: the picture chosen for them, or else an
    /// album's cover.
    pub(crate) fn artist_picture(&self, artist: &ArtistSummary) -> Option<Arc<Image>> {
        let chosen = self.library_store.artist_pictures.get(&artist.key);
        chosen
            .and_then(|cover| self.custom_covers.get(cover).cloned())
            .or_else(|| artist.thumb.clone())
    }

    /// Give an artist a picture, or with `None` go back to an album's cover.
    pub(crate) fn set_artist_picture(
        &mut self,
        key: &str,
        picture: Option<CustomCover>,
        cx: &mut Context<Self>,
    ) {
        let pictures = &mut self.library_store.artist_pictures;
        match picture {
            Some(picture) => pictures.insert(key.to_string(), picture),
            None => pictures.remove(key),
        };
        self.library_dirty = true;
        self.prune_custom_covers();
        cx.notify();
    }

    /// Ask for an image file, and open the crop window with it.
    pub(crate) fn prompt_picture(&mut self, of: PictureOf, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose image".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                // A switch the user can see shouldn't flip by itself.
                let filter = this
                    .crop_editor
                    .as_ref()
                    .map_or_else(ImageFilter::default, |ed| ed.filter);
                let cover = CustomCover {
                    path,
                    crop: None,
                    filter,
                };
                this.open_crop_editor(of, cover, cx);
            })
            .ok();
        })
        .detach();
    }
}
