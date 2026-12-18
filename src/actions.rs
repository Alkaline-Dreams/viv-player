//! Everything a keyboard shortcut can do.

use gpui::actions;

actions!(
    viv_player,
    [
        PlayPause,
        NextTrack,
        PrevTrack,
        SeekForward,
        SeekBackward,
        VolumeUp,
        VolumeDown,
        ToggleMute,
        ToggleFavorite,
        ToggleTrackInfo,
        ToggleLyrics,
        ToggleQueue,
        ToggleShuffle,
        CycleRepeat,
        FocusSearch,
        SelectAll,
        OpenSettings,
        CloseMenu,
        NavBack,
        NavForward,
        Quit
    ]
);
