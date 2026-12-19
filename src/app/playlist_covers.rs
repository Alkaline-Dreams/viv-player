//! Playlist icons, gradients and cover images.

use std::path::PathBuf;

use gpui::{Context, PathPromptOptions, Window};

use crate::{
    app::{MusicPlayer, state::ActiveInput},
    library::{PlaylistCoverMode, PlaylistGradient, PlaylistIcon},
    settings::{self, palette},
    tags::metadata,
    ui::color_picker::{ColorPickerState, ColorPickerTarget},
};

impl MusicPlayer {
    /// Drop cached custom playlist cover images no longer referenced by any playlist.
    pub(crate) fn prune_playlist_custom_covers(&mut self) {
        if self.playlist_custom_covers.is_empty() {
            return;
        }
        let live: std::collections::HashSet<&std::path::Path> = self
            .library_store
            .playlists
            .iter()
            .filter_map(|pl| match &pl.cover_mode {
                PlaylistCoverMode::Image(p) => Some(p.as_path()),
                _ => None,
            })
            .collect();
        self.playlist_custom_covers
            .retain(|path, _| live.contains(path.as_path()));
    }

    pub(crate) fn preload_playlist_custom_covers(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self
            .library_store
            .playlists
            .iter()
            .filter_map(|pl| match &pl.cover_mode {
                PlaylistCoverMode::Image(p) if !self.playlist_custom_covers.contains_key(p) => {
                    Some(p.clone())
                }
                _ => None,
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .filter_map(|p| {
                    let img = metadata::load_custom_cover(&p)?;
                    Some((p, img))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            if loaded.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                for (path, img) in loaded {
                    this.playlist_custom_covers.insert(path, img);
                }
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

    pub(crate) fn prompt_playlist_cover_image(&mut self, pl_ix: usize, cx: &mut Context<Self>) {
        if pl_ix >= self.library_store.playlists.len() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose playlist cover image".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let img = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    async move { metadata::load_custom_cover(&path) }
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(img) = img else {
                    this.status = Some("Couldn't load that image file.".into());
                    cx.notify();
                    return;
                };
                if let Some(pl) = this.library_store.playlists.get_mut(pl_ix) {
                    this.playlist_custom_covers.insert(path.clone(), img);
                    pl.cover_mode = PlaylistCoverMode::Image(path);
                    this.library_dirty = true;
                    this.invalidate_playlist_cache();
                    if this.engine.is_some() {
                        this.status = None;
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}
