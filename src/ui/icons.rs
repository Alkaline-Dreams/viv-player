//! SVG icons, compiled into the binary and served to GPUI as assets.
//!
//! GPUI draws an SVG as a mask, so the colour comes from `text_color`
//! and the colours inside the files do not matter.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, Styled, Svg, px, rgb, svg};

macro_rules! icons {
    ($($variant:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($variant),* }

        impl Icon {
            const ALL: &[Icon] = &[$(Icon::$variant),*];

            pub fn path(self) -> &'static str {
                match self { $(Icon::$variant => concat!("icons/", $name, ".svg")),* }
            }

            fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => include_bytes!(concat!("../../assets/icons/", $name, ".svg"))),*
                }
            }
        }
    };
}

icons! {
    Play => "play",
    Pause => "pause",
    Stop => "stop",
    Prev => "prev",
    Next => "next",
    FilePlus => "file-plus",
    FolderPlus => "folder-plus",
    Import => "import",
    Trash => "trash",
    Folder => "folder",
    Settings => "settings",
    Shuffle => "shuffle",
    Repeat => "repeat",
    RepeatOne => "repeat-one",
    Copy => "copy",
    Music => "music",
    Wolf => "wolf",
    Lyrics => "lyrics",
    VolumeHigh => "volume-high",
    VolumeLow => "volume-low",
    VolumeMute => "volume-mute",
    Search => "search",
    Disc => "disc",
    Users => "users",
    Queue => "queue",
    Sort => "sort",
    Heart => "heart",
    HeartFilled => "heart-filled",
    Refresh => "refresh",
    History => "history",
    Chart => "chart",
    Plus => "plus",
    Close => "close",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    More => "more",
    Check => "check",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
    Edit => "edit",
    Info => "info",
    Alert => "alert",
    Cassette => "cassette",
    Flame => "flame",
    Moon => "moon",
    Sun => "sun",
    Bolt => "bolt",
    Headphones => "headphones",
    Star => "star",
    Compass => "compass",
    Piano => "piano",
    Planet => "planet",
    Rocket => "rocket",
    Mountain => "mountain",
    Bee => "bee",
    Rain => "rain",
    Snowflake => "snowflake",
    Leaf => "leaf",
    Flower => "flower",
    Coffee => "coffee",
    Car => "car",
    Gamepad => "gamepad",
    Dumbbell => "dumbbell",
    Crown => "crown",
    Gem => "gem",
    Ghost => "ghost",
    Skull => "skull",
    FullScreen => "fullscreen",
    ExitFullScreen => "fullscreen-exit",
    Waves => "waves",
}

/// An icon element of the given size and 0xRRGGBB colour.
pub fn icon(icon: Icon, size: f32, color: u32) -> Svg {
    icon_tinted(icon, size, rgb(color).into())
}

/// An icon with any colour, e.g. one that is being animated.
pub fn icon_tinted(icon: Icon, size: f32, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL
            .iter()
            .find(|i| i.path() == path)
            .map(|i| Cow::Borrowed(i.bytes())))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|i| i.path())
            .filter(|p| p.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}
