// Hide the console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod app;
mod audio;
mod files;
mod format;
mod history;
mod library;
mod lyrics;
mod m3u;
mod settings;
mod storage;
mod tags;
mod theme;
mod ui;
mod web;

use std::rc::Rc;

use gpui::{App, Bounds, KeyBinding, WindowBounds, WindowOptions, point, prelude::*, px, size};
use gpui_platform::application;

use crate::{
    actions::{
        CloseMenu, FocusSearch, NavBack, NavForward, NextBackground, NextTrack, OpenSettings,
        PlayPause, PrevTrack, Quit, SeekBackward, SeekForward, SelectAll, ToggleFavorite,
        ToggleFullView, ToggleLyrics, ToggleMute, ToggleQueue, ToggleRepeat, ToggleShuffle,
        ToggleTrackInfo, VolumeDown, VolumeUp,
    },
    app::MusicPlayer,
    settings::{Settings, WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH},
    ui::{icons::Assets, layers::Shell},
};

pub(crate) const APP_NAME: &str = "V.IV Player";

fn main() {
    application().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("space", PlayPause, Some("MusicPlayer")),
            KeyBinding::new("right", NextTrack, Some("MusicPlayer")),
            KeyBinding::new("left", PrevTrack, Some("MusicPlayer")),
            KeyBinding::new("shift-right", SeekForward, Some("MusicPlayer")),
            KeyBinding::new("shift-left", SeekBackward, Some("MusicPlayer")),
            KeyBinding::new("up", VolumeUp, Some("MusicPlayer")),
            KeyBinding::new("down", VolumeDown, Some("MusicPlayer")),
            KeyBinding::new("m", ToggleMute, Some("MusicPlayer")),
            KeyBinding::new("f", ToggleFavorite, Some("MusicPlayer")),
            KeyBinding::new("i", ToggleTrackInfo, Some("MusicPlayer")),
            KeyBinding::new("l", ToggleLyrics, Some("MusicPlayer")),
            KeyBinding::new("q", ToggleQueue, Some("MusicPlayer")),
            KeyBinding::new("b", NextBackground, Some("MusicPlayer")),
            KeyBinding::new("f11", ToggleFullView, Some("MusicPlayer")),
            KeyBinding::new("ctrl-f", FocusSearch, Some("MusicPlayer")),
            KeyBinding::new("/", FocusSearch, Some("MusicPlayer")),
            KeyBinding::new("ctrl-a", SelectAll, Some("MusicPlayer")),
            KeyBinding::new("escape", CloseMenu, Some("MusicPlayer")),
            KeyBinding::new("s", ToggleShuffle, Some("MusicPlayer")),
            KeyBinding::new("r", ToggleRepeat, Some("MusicPlayer")),
            KeyBinding::new("alt-left", NavBack, None),
            KeyBinding::new("alt-right", NavForward, None),
            KeyBinding::new("ctrl-,", OpenSettings, Some("MusicPlayer")),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);

        let initial_window_bounds = match Settings::peek().window_bounds {
            Some(wb) => {
                let b = Bounds::new(point(px(wb.x), px(wb.y)), size(px(wb.width), px(wb.height)));
                if wb.maximized {
                    WindowBounds::Maximized(b)
                } else {
                    WindowBounds::Windowed(b)
                }
            }
            None => WindowBounds::Windowed(Bounds::centered(None, size(px(1320.), px(880.)), cx)),
        };
        let player_entity = Rc::new(std::cell::OnceCell::new());
        let window_player = Rc::clone(&player_entity);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(initial_window_bounds),
                window_min_size: Some(size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let entity = cx.new(|cx| MusicPlayer::new(window, cx));
                let _ = window_player.set(entity.downgrade());
                cx.new(|cx| Shell::new(entity, window, cx))
            },
        )
        .detach_and_log_err(cx);

        let quit_player = Rc::clone(&player_entity);
        cx.on_action(move |_: &Quit, cx| {
            if let Some(player) = quit_player.get() {
                player
                    .update(cx, |this, _| {
                        this.flush_persistence();
                    })
                    .ok();
            }
            cx.quit();
        });

        cx.on_window_closed(move |cx, _| {
            if let Some(player) = player_entity.get() {
                player
                    .update(cx, |this, _| {
                        this.flush_persistence();
                    })
                    .ok();
            }
            cx.quit();
        })
        .detach();
        cx.activate(true);
    });
}
