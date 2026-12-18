// Hide the console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod library;
mod lyrics;
mod settings;
mod tags;
mod ui;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering as AtomicOrdering},
    },
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, DragMoveEvent, ExternalPaths,
    FocusHandle, Hsla, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    NavigationDirection, ObjectFit, PathPromptOptions, Pixels, Point, Rgba, ScrollEvent,
    ScrollHandle, SharedString, Stateful, UniformListScrollHandle, Window, WindowBounds,
    WindowOptions, actions, canvas, div, point, prelude::*, px, relative, rgb, size,
};
use gpui_platform::application;

use crate::{
    audio::{
        engine::AudioEngine,
        media_keys::{MediaKey, MediaKeys, NowPlaying, PlayState},
        playback::{self, Repeat, Rng, ShufflePick},
    },
    library::{
        CachedTags, LibraryStore, LibraryTrack, PlaylistCoverMode, PlaylistGradient, PlaylistIcon,
        SongSort, UserPlaylist, natural_cmp,
    },
    lyrics::{
        Lyrics,
        anim::{self, LyricsAnim},
        backdrop::{LyricsBackdrop, LyricsBgState},
        sweep,
    },
    settings::{Settings, palette},
    tags::metadata::{self, TrackMeta},
    ui::{
        color_picker::{self, ColorPickerState, ColorPickerTarget},
        decoded_images::{self, DecodedImages, art},
        icons::{Assets, Icon, icon, icon_tinted},
        smooth_scroll::SmoothScroll,
        tag_editor,
        text_edit::{self, EditOutcome},
        views::{self, NavView, scaled},
    },
};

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
        OpenSettings,
        CloseMenu,
        NavBack,
        NavForward,
        Quit
    ]
);

pub(crate) const APP_NAME: &str = "V.IV Player";
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "m4a", "m4b", "mp4", "aac",
];
const ART_SIZE: f32 = 64.;
/// Song rows hold two lines: title and artist.
pub(crate) const ROW_HEIGHT: f32 = 68.;
/// Album-art thumbnails in track rows.
pub(crate) const THUMB_SIZE: f32 = 52.;

// ---------- window-size scaling ----------
/// Base rem (all text and rem-based spacing) at the reference window width.
const BASE_REM: f32 = 20.;
/// Window width the fixed sizes above were tuned for.
const REFERENCE_WIDTH: f32 = 1320.;
/// `f32::to_bits` of the current UI scale (1.0 at `REFERENCE_WIDTH`).
static UI_SCALE_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Gentle UI scale for a window width: grows half as fast as the width and is
/// clamped so small windows stay usable and very wide ones don't get cartoonish.
pub(crate) fn ui_scale_for_width(width: f32) -> f32 {
    (1. + (width / REFERENCE_WIDTH - 1.) * 0.5).clamp(0.92, 1.15)
}

/// Current UI scale, updated from the window width at the start of each render.
pub(crate) fn ui_scale() -> f32 {
    f32::from_bits(UI_SCALE_BITS.load(AtomicOrdering::Relaxed))
}

/// Song-row height at the current scale (rows hold two lines of rem text).
pub(crate) fn row_height() -> f32 {
    (ROW_HEIGHT * ui_scale()).round()
}

/// Row thumbnail size at the current scale.
pub(crate) fn thumb_size() -> f32 {
    (THUMB_SIZE * ui_scale()).round()
}

// ---------- synced lyrics look ----------
const LYRIC_ALPHA_UPCOMING: f32 = 0.40;
const LYRIC_ALPHA_SUNG: f32 = 0.24;
const LYRIC_ALPHA_UNSUNG: f32 = 0.55;
const LYRIC_ALPHA_HOVER: f32 = 0.70;
const LYRIC_EDGE_FADE: f32 = 56.;

// ---------- colours ----------
pub(crate) const SIDEBAR_BG: u32 = 0x121419;
pub(crate) const BG: u32 = 0x16181d;
pub(crate) const PANEL: u32 = 0x1e2128;
pub(crate) const ROW_HOVER: u32 = 0x2a2e37;
pub(crate) const BUTTON: u32 = 0x2c313b;
pub(crate) const BUTTON_HOVER: u32 = 0x3a404d;
pub(crate) const TRACK_BG: u32 = 0x343944;
pub(crate) const THUMB: u32 = 0xf2f4f8;
pub(crate) const TEXT: u32 = 0xe6e8ee;
pub(crate) const MUTED: u32 = 0x8a90a0;
pub(crate) const DIM: u32 = 0x5d6270;
pub(crate) const ERROR: u32 = 0xff6b6b;

/// One entry in the active playback queue.
pub(crate) struct Track {
    id: u64,
    path: PathBuf,
    title: SharedString,
    artist: Option<SharedString>,
    album: Option<SharedString>,
    duration: Option<Duration>,
    thumb: Option<Arc<gpui::Image>>,
    tags_loaded: bool,
    played: bool,
    /// True for one-off tracks inserted via "Play next" / "Add to queue" so they
    /// are consumed after playing instead of replaying every Repeat All loop.
    transient: bool,
}

impl Track {
    fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            title: file_title(&path).into(),
            path,
            artist: None,
            album: None,
            duration: None,
            thumb: None,
            tags_loaded: false,
            played: false,
            transient: false,
        }
    }

    fn from_library(id: u64, lib: &LibraryTrack) -> Self {
        Self {
            id,
            path: lib.path.clone(),
            title: lib.title.clone(),
            artist: lib.artist.clone(),
            album: lib.album.clone(),
            duration: lib.duration,
            thumb: lib.thumb.clone(),
            tags_loaded: lib.tags_loaded,
            played: false,
            transient: false,
        }
    }

    fn apply_tags(&mut self, tags: &metadata::BasicTags) {
        if let Some(title) = &tags.title {
            self.title = title.clone().into();
        }
        self.artist = tags.artist.clone().map(Into::into);
        self.album = tags.album.clone().map(Into::into);
        self.duration = tags.duration;
        if tags.thumb.is_some() {
            self.thumb = tags.thumb.clone();
        }
        self.tags_loaded = true;
    }
}

pub(crate) fn file_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SliderKind {
    Seek,
    Volume,
    ColorSv,
    ColorHue,
    /// Dragging the sidebar's right edge.
    Sidebar,
    /// Dragging a list's scrollbar thumb.
    Scrollbar(ScrollTarget),
    /// Drag-selecting text in the playlist name field.
    TextSelect,
    /// Drag-selecting text in the search field.
    SearchSelect,
    /// Drag-selecting text in a box of the song editor.
    TagSelect(usize),
}

/// Which scrolling track list or grid a scrollbar drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScrollTarget {
    /// Songs, Favorites, album/artist tracks and playlists (`library_scroll`).
    Library,
    /// Albums and Artists card grids (`grid_scroll`).
    Grid,
    /// The playback queue (`playlist_scroll`).
    Queue,
}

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

/// Which text field is capturing typed keystrokes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveInput {
    Search,
    PlaylistName(usize),
    ColorHex,
    /// A box of the song editor.
    Tag(usize),
}

/// What a right-click menu is acting upon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContextTarget {
    Queue(usize),
    Library {
        path: PathBuf,
        /// `(playlist_index, track_index_in_playlist)` when opened inside a user playlist.
        playlist_row: Option<(usize, usize)>,
    },
    SidebarPlaylist(usize),
}

pub(crate) struct ContextMenu {
    pub(crate) target: ContextTarget,
    pub(crate) position: Point<Pixels>,
}

/// One row inside a cached playlist view, pointing back to `library_tracks`
/// without cloning `LibraryTrack` structs on every frame.
pub(crate) struct PlaylistRowRef {
    pub(crate) orig_ix: usize,
    pub(crate) lib_ix: Option<usize>,
    pub(crate) fallback_path: PathBuf,
}

/// Where the active playback queue was started from, so edits to Favorites
/// or a playing Playlist stay live-synced in the Queue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum QueueSource {
    #[default]
    None,
    Favorites,
    Playlist(usize),
}

/// Cached resolved & filtered view for the active playlist so 60–144 FPS
/// playback frames never re-filter or clone tracks.
pub(crate) struct PlaylistViewCache {
    pub(crate) pl_ix: usize,
    pub(crate) total_count: usize,
    pub(crate) total_duration: Duration,
    pub(crate) visible_paths: Vec<PathBuf>,
    pub(crate) rows: Vec<PlaylistRowRef>,
}

/// Cached filtered/sorted/grouped library views so 60–144 FPS playback frames
/// and search keystrokes only rebuild what the active view actually needs.
pub(crate) struct ViewCache {
    pub(crate) songs_dirty: bool,
    pub(crate) albums_dirty: bool,
    pub(crate) albums_filter_dirty: bool,
    pub(crate) artists_dirty: bool,
    pub(crate) artists_filter_dirty: bool,
    pub(crate) playlist_dirty: bool,
    pub(crate) playlist_grids_dirty: bool,

    pub(crate) songs: Vec<usize>,
    pub(crate) favorites: Vec<usize>,
    pub(crate) filtered_albums: Option<Vec<library::AlbumSummary>>,
    pub(crate) all_albums: Vec<library::AlbumSummary>,
    pub(crate) filtered_artists: Option<Vec<library::ArtistSummary>>,
    pub(crate) all_artists: Vec<library::ArtistSummary>,
    pub(crate) playlist: Option<PlaylistViewCache>,
    /// Up to 4 distinct album-art thumbnails per playlist (indexed by `pl_ix`)
    /// for O(1) rendering of 2x2 collage covers in the sidebar and header.
    pub(crate) playlist_grid_thumbs: Vec<Vec<Arc<gpui::Image>>>,
}

impl Default for ViewCache {
    fn default() -> Self {
        Self {
            songs_dirty: true,
            albums_dirty: true,
            albums_filter_dirty: true,
            artists_dirty: true,
            artists_filter_dirty: true,
            playlist_dirty: true,
            playlist_grids_dirty: true,
            songs: Vec::new(),
            favorites: Vec::new(),
            filtered_albums: None,
            all_albums: Vec::new(),
            filtered_artists: None,
            all_artists: Vec::new(),
            playlist: None,
            playlist_grid_thumbs: Vec::new(),
        }
    }
}

impl ViewCache {
    pub(crate) fn visible_albums(&self) -> &[library::AlbumSummary] {
        self.filtered_albums.as_deref().unwrap_or(&self.all_albums)
    }

    pub(crate) fn visible_artists(&self) -> &[library::ArtistSummary] {
        self.filtered_artists
            .as_deref()
            .unwrap_or(&self.all_artists)
    }
}

/// State of the Track Info modal.
pub(crate) enum InfoModalState {
    Loading(PathBuf),
    Ready(Box<metadata::TrackInfo>),
}

pub(crate) struct MusicPlayer {
    pub(crate) engine: Option<AudioEngine>,
    /// Active playback queue.
    pub(crate) tracks: Vec<Track>,
    next_track_id: u64,
    queue_scan_gen: u64,
    library_scan_gen: u64,
    pub(crate) current: Option<usize>,
    pub(crate) duration: Option<Duration>,
    pub(crate) position: Duration,
    pub(crate) active: bool,
    pub(crate) meta: Option<TrackMeta>,
    pub(crate) status: Option<SharedString>,
    focus_handle: FocusHandle,
    volume_before_mute: f32,

    // ---- navigation, library & search ----
    pub(crate) nav: NavView,
    last_non_lyrics_view: NavView,
    nav_back_stack: Vec<NavView>,
    nav_forward_stack: Vec<NavView>,
    pub(crate) library_store: LibraryStore,
    library_dirty: bool,
    saving_library: bool,
    pub(crate) library_tracks: Vec<LibraryTrack>,
    pub(crate) library_by_path: HashMap<PathBuf, usize>,
    pub(crate) view_cache: ViewCache,
    pub(crate) scanning_library: usize,
    pub(crate) search_query: String,
    pub(crate) search_edit: text_edit::TextEdit,
    pub(crate) search_layout: std::rc::Rc<std::cell::RefCell<text_edit::FieldLayout>>,
    pub(crate) active_input: Option<ActiveInput>,
    external_drag_over: bool,
    /// Saved timestamp from the previous session, applied the first time the
    /// restored track is played.
    restored_resume_pos: Option<Duration>,

    // ---- slider dragging & hover ----
    dragging: Option<SliderKind>,
    seek_preview: Option<f32>,
    seek_hover: Option<f32>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_sv_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_hue_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_picker: Option<ColorPickerState>,

    // ---- lyrics & scrolling ----
    pub(crate) lyrics_anim: LyricsAnim,
    window_title: String,
    /// Media keys and the system's now-playing display.
    media_keys: Option<MediaKeys>,
    pub(crate) anim_origin: Instant,
    pub(crate) context_menu: Option<ContextMenu>,
    pub(crate) drag: Option<PlaylistDrag>,
    pub(crate) playlist_scroll: UniformListScrollHandle,
    pub(crate) library_scroll: UniformListScrollHandle,
    pub(crate) grid_scroll: UniformListScrollHandle,
    pub(crate) playlist_smooth: SmoothScroll,
    pub(crate) library_smooth: SmoothScroll,
    pub(crate) grid_smooth: SmoothScroll,
    pub(crate) lyrics_smooth: SmoothScroll,
    pub(crate) settings_smooth: SmoothScroll,
    pub(crate) info_smooth: SmoothScroll,
    pub(crate) sidebar_smooth: SmoothScroll,
    pub(crate) info_modal: Option<InfoModalState>,
    pub(crate) tag_editor: Option<tag_editor::TagEditor>,
    tag_editor_id: u64,
    pub(crate) editor_smooth: SmoothScroll,
    /// The playing file is closed for a moment while a save replaces it.
    swapping_file: bool,
    /// The per-song lyrics timing panel is open on the Lyrics page.
    lyrics_sync_open: bool,
    pub(crate) picking_playlist_icon: Option<usize>,
    /// Loaded custom playlist cover images keyed by their disk path.
    pub(crate) playlist_custom_covers: HashMap<PathBuf, Arc<gpui::Image>>,
    /// Where on the scrollbar thumb the pointer grabbed it (px from its top).
    scrollbar_grab: f32,
    /// The playlist name being typed while `active_input` is `PlaylistName`.
    /// The playlist keeps its old name until the edit is committed.
    pub(crate) rename_edit: Option<text_edit::TextEdit>,
    /// What the name field measured when last drawn, for mouse clicks.
    pub(crate) rename_layout: std::rc::Rc<std::cell::RefCell<text_edit::FieldLayout>>,
    /// Which decoded covers to keep; the rest are freed.
    decoded_images: DecodedImages,
    /// GPU-accelerated moving blurred album-art background for the Lyrics view.
    lyrics_bg: LyricsBgState,

    // ---- play order ----
    pub(crate) queue_source: QueueSource,
    pub(crate) shuffle: bool,
    pub(crate) repeat: Repeat,
    history: Vec<u64>,
    forward: Vec<u64>,
    /// Explicitly queued track IDs ("Play next" / "Add to queue"), played in
    /// order before resuming normal or shuffled playback.
    pub(crate) up_next_queue: Vec<u64>,
    rng: Rng,

    // ---- settings ----
    pub(crate) settings: Settings,
    saved_settings: Settings,
    cli_session: bool,
    pub(crate) show_settings: bool,
    save_countdown: u8,
}

impl Drop for MusicPlayer {
    fn drop(&mut self) {
        self.flush_persistence();
    }
}

const HISTORY_LIMIT: usize = 500;

pub(crate) struct PlaylistDrag {
    pub(crate) from: usize,
    pub(crate) gap: Option<usize>,
    pub(crate) pointer: Point<Pixels>,
    pub(crate) list: Bounds<Pixels>,
    pub(crate) last_frame: Option<Instant>,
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

#[derive(Clone)]
pub(crate) struct DraggedTrack {
    pub(crate) ix: usize,
    pub(crate) path: PathBuf,
    pub(crate) reorderable: bool,
    pub(crate) title: SharedString,
    pub(crate) artist: Option<SharedString>,
    pub(crate) grab: Point<Pixels>,
}

impl Render for DraggedTrack {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.grab.x + px(12.))
            .pt((self.grab.y - px(18.)).max(px(0.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .max_w(px(280.))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(Hsla::from(rgb(palette().accent)))
                    .shadow_lg()
                    .text_color(rgb(TEXT))
                    .child(icon(Icon::Music, 16., palette().accent))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(self.title.clone()))
                            .when_some(self.artist.clone(), |d, a| {
                                d.child(div().truncate().text_xs().text_color(rgb(MUTED)).child(a))
                            }),
                    ),
            )
    }
}

fn shifted_index(ix: usize, from: usize, to: usize) -> usize {
    if ix == from {
        to
    } else if from < ix && ix <= to {
        ix - 1
    } else if to <= ix && ix < from {
        ix + 1
    } else {
        ix
    }
}

pub(crate) fn thumbnail(thumb: Option<Arc<gpui::Image>>, size: f32) -> Div {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(5.))
        .overflow_hidden();
    match thumb {
        Some(thumb) => tile.child(
            art(thumb)
                .size_full()
                .rounded(px(5.))
                .object_fit(ObjectFit::Cover),
        ),
        None => tile
            .bg(rgb(TRACK_BG))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Music, size * 0.45, DIM)),
    }
}

fn shift(d: Duration, ms: i32) -> Duration {
    let delta = Duration::from_millis(ms.unsigned_abs() as u64);
    if ms >= 0 {
        d + delta
    } else {
        d.saturating_sub(delta)
    }
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn with_alpha(color: u32, alpha: f32) -> Hsla {
    Rgba {
        a: alpha,
        ..rgb(color)
    }
    .into()
}

impl MusicPlayer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (engine, status) = match AudioEngine::new() {
            Ok(engine) => (Some(engine), None),
            Err(err) => (None, Some(format!("{err:#}").into())),
        };

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        window.set_rem_size(px(BASE_REM));
        window.focus(&focus_handle, cx);

        let mut settings = Settings::load();
        let had_library_file = LibraryStore::exists_on_disk();
        let mut library_store = LibraryStore::load();

        // First-run migration: carry over any tracks from the old playlist into
        // the library, and auto-connect the user's OS Music folder if present.
        let mut migrated = false;
        if !settings.library_initialized {
            settings.library_initialized = true;
            if !had_library_file {
                for p in &settings.playlist {
                    if !library_store.standalone_files.contains(p) {
                        library_store.standalone_files.push(p.clone());
                        migrated = true;
                    }
                }
                if library_store.folders.is_empty()
                    && let Some(music_dir) = library::default_music_folder()
                {
                    library_store.folders.push(music_dir);
                    migrated = true;
                }
            }
        }

        let playlist_scroll = UniformListScrollHandle::new();
        let library_scroll = UniformListScrollHandle::new();
        let grid_scroll = UniformListScrollHandle::new();
        let lyrics_anim = LyricsAnim::new();
        let lyrics_scroll = lyrics_anim.scroll.clone();
        settings::set_accent(settings.accent);

        let mut player = Self {
            engine,
            tracks: Vec::new(),
            next_track_id: 0,
            queue_scan_gen: 0,
            library_scan_gen: 0,
            current: None,
            duration: None,
            position: Duration::ZERO,
            active: false,
            meta: None,
            status,
            focus_handle,
            volume_before_mute: 0.7,
            nav: NavView::Songs,
            last_non_lyrics_view: NavView::Songs,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            library_store,
            library_dirty: migrated,
            saving_library: false,
            library_tracks: Vec::new(),
            library_by_path: HashMap::new(),
            view_cache: ViewCache::default(),
            scanning_library: 0,
            search_query: String::new(),
            search_edit: text_edit::TextEdit::new_empty(80),
            search_layout: Default::default(),
            active_input: None,
            external_drag_over: false,
            restored_resume_pos: None,
            dragging: None,
            seek_preview: None,
            seek_hover: None,
            seek_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            color_sv_bounds: Rc::default(),
            color_hue_bounds: Rc::default(),
            color_picker: None,
            lyrics_anim,
            window_title: String::new(),
            media_keys: MediaKeys::new(window),
            anim_origin: Instant::now(),
            context_menu: None,
            drag: None,
            playlist_scroll: playlist_scroll.clone(),
            library_scroll: library_scroll.clone(),
            grid_scroll: grid_scroll.clone(),
            playlist_smooth: SmoothScroll::new(playlist_scroll.0.borrow().base_handle.clone()),
            library_smooth: SmoothScroll::new(library_scroll.0.borrow().base_handle.clone()),
            grid_smooth: SmoothScroll::new(grid_scroll.0.borrow().base_handle.clone()),
            lyrics_smooth: SmoothScroll::new(lyrics_scroll),
            settings_smooth: SmoothScroll::new(ScrollHandle::new()),
            info_smooth: SmoothScroll::new(ScrollHandle::new()),
            sidebar_smooth: SmoothScroll::new(ScrollHandle::new()),
            info_modal: None,
            tag_editor: None,
            tag_editor_id: 0,
            editor_smooth: SmoothScroll::new(ScrollHandle::new()),
            swapping_file: false,
            lyrics_sync_open: false,
            picking_playlist_icon: None,
            playlist_custom_covers: HashMap::new(),
            scrollbar_grab: 0.,
            rename_edit: None,
            rename_layout: Default::default(),
            decoded_images: DecodedImages::new(decoded_images::MAX_DECODED),
            lyrics_bg: LyricsBgState::new(palette().accent),
            queue_source: QueueSource::None,
            shuffle: settings.shuffle,
            repeat: settings.repeat,
            history: Vec::new(),
            forward: Vec::new(),
            up_next_queue: Vec::new(),
            rng: Rng::from_time(),
            saved_settings: settings.clone(),
            settings: settings.clone(),
            cli_session: false,
            show_settings: false,
            save_countdown: 10,
        };
        if let Some(engine) = &player.engine {
            engine.set_volume(settings.volume);
        }

        // Command line arguments
        let mut autoplay = false;
        let mut open_lyrics = false;
        let mut paths = Vec::new();
        for arg in std::env::args_os().skip(1) {
            match arg.to_str() {
                Some("--play") => autoplay = true,
                Some("--lyrics") => open_lyrics = true,
                Some("--settings") => player.show_settings = true,
                _ => paths.push(PathBuf::from(arg)),
            }
        }

        // Kick off background library scan and custom playlist cover loading right away.
        player.rescan_library(cx);
        player.preload_playlist_custom_covers(cx);

        if paths.is_empty() && settings.restore_playlist {
            let saved: Vec<PathBuf> = settings
                .playlist
                .iter()
                .filter(|p| p.exists())
                .cloned()
                .collect();
            let mut audio = Vec::new();
            for path in saved {
                collect_audio_paths(&path, &mut audio, 0);
            }
            player.add_queue_paths(audio, false, cx);
            player.current = settings
                .last_track
                .as_ref()
                .and_then(|path| player.tracks.iter().position(|t| &t.path == path));
            if let Some(cur) = player.current {
                let path = &player.tracks[cur].path;
                if let Some(cached) = player.library_store.tag_cache.get(path) {
                    player.duration = cached.duration_ms.map(Duration::from_millis);
                }
                if settings.last_position_ms > 0 {
                    let pos = Duration::from_millis(settings.last_position_ms);
                    player.position = pos;
                    player.restored_resume_pos = Some(pos);
                }
            }
        } else if !paths.is_empty() {
            player.cli_session = true;
            player.nav = NavView::Queue;
            player.last_non_lyrics_view = NavView::Queue;
            let mut audio = Vec::new();
            for path in paths {
                collect_audio_paths(&path, &mut audio, 0);
            }
            player.add_queue_paths(audio, true, cx);
        }

        if open_lyrics {
            player.nav = NavView::Lyrics;
        }
        if autoplay && !player.tracks.is_empty() {
            player.play_index(player.current.unwrap_or(0), cx);
        }
        player
    }

    // ---------- persistence ----------

    fn settings_snapshot(&self) -> Settings {
        let (playlist, last_track, last_position_ms) = if self.cli_session {
            (
                self.settings.playlist.clone(),
                self.settings.last_track.clone(),
                self.settings.last_position_ms,
            )
        } else if self.settings.restore_playlist {
            let cur_track = self
                .current
                .and_then(|c| self.tracks.get(c))
                .map(|t| t.path.clone());
            let pos_ms = if cur_track.is_some() {
                self.position.as_millis() as u64
            } else {
                0
            };
            (
                self.tracks.iter().map(|t| t.path.clone()).collect(),
                cur_track,
                pos_ms,
            )
        } else {
            (Vec::new(), None, 0)
        };
        Settings {
            volume: if self.engine.is_some() {
                self.volume()
            } else {
                self.settings.volume
            },
            shuffle: self.shuffle,
            repeat: self.repeat,
            playlist,
            last_track,
            last_position_ms,
            ..self.settings.clone()
        }
    }

    /// Synchronous flush called on quit / window close / Drop.
    pub(crate) fn flush_persistence(&mut self) -> bool {
        let mut status_changed = false;
        let now = self.settings_snapshot();
        if now != self.saved_settings {
            if let Err(err) = now.save() {
                self.status = Some(format!("Couldn't save settings: {err}").into());
                status_changed = true;
            }
            self.saved_settings = now;
        }
        if self.library_dirty || self.saving_library {
            if let Err(err) = self.library_store.save() {
                self.status = Some(format!("Couldn't save library: {err}").into());
                status_changed = true;
            } else {
                self.library_dirty = false;
                self.saving_library = false;
            }
        }
        status_changed
    }

    /// Periodic background save: writes small `settings.json` directly and
    /// offloads `library.json` serialization & disk I/O to a worker thread so
    /// toggling favorites or finishing a scan never stutters the UI.
    fn save_periodic(&mut self, cx: &mut Context<Self>) -> bool {
        let mut status_changed = false;
        let now = self.settings_snapshot();
        if now != self.saved_settings {
            if let Err(err) = now.save() {
                self.status = Some(format!("Couldn't save settings: {err}").into());
                status_changed = true;
            }
            self.saved_settings = now;
        }
        if self.library_dirty && self.scanning_library == 0 && !self.saving_library {
            let snapshot = self.library_store.clone();
            self.library_dirty = false;
            self.saving_library = true;
            let task = cx
                .background_executor()
                .spawn(async move { snapshot.save() });
            cx.spawn(async move |this, cx| {
                let res = task.await;
                this.update(cx, |this, cx| {
                    this.saving_library = false;
                    if let Err(err) = res {
                        this.library_dirty = true;
                        this.status = Some(format!("Couldn't save library: {err}").into());
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        status_changed
    }

    /// Act on media keys pressed since the last tick, then tell the system
    /// what's playing. Runs from the timer rather than rendering so it keeps
    /// working while the window is minimized.
    fn sync_media_keys(&mut self, cx: &mut Context<Self>) {
        let Some(keys) = &self.media_keys else { return };
        for key in keys.take_pressed() {
            match key {
                MediaKey::Play if !self.is_playing() => self.toggle_play(cx),
                MediaKey::Pause if self.is_playing() => self.toggle_play(cx),
                MediaKey::Play | MediaKey::Pause => {}
                MediaKey::Next => self.next(cx),
                MediaKey::Previous => self.prev(cx),
                MediaKey::Stop => self.stop(cx),
            }
        }
        let state = if self.is_playing() {
            PlayState::Playing
        } else if self.active {
            PlayState::Paused
        } else {
            PlayState::Stopped
        };
        let song = self
            .current
            .and_then(|ix| self.tracks.get(ix))
            .map(|t| NowPlaying {
                title: t.title.clone(),
                artist: t.artist.clone().unwrap_or_default(),
                album: t.album.clone().unwrap_or_default(),
                cover: t.thumb.clone(),
            });
        if let Some(keys) = &mut self.media_keys {
            keys.update(state, song);
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.sync_media_keys(cx);
        let mut notify = false;
        self.save_countdown = self.save_countdown.saturating_sub(1);
        if self.save_countdown == 0 {
            self.save_countdown = 10;
            notify |= self.save_periodic(cx);
        }

        let Some(engine) = &self.engine else {
            if notify {
                cx.notify();
            }
            return;
        };
        if !self.active || self.swapping_file {
            if notify {
                cx.notify();
            }
            return;
        }
        if engine.is_empty() {
            self.active = false;
            self.track_ended(cx);
        } else {
            self.position = engine.position();
            self.update_lyric_line();
        }
        cx.notify();
    }

    // ---------- navigation & search ----------

    pub(crate) fn can_go_back(&self) -> bool {
        !self.nav_back_stack.is_empty()
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        !self.nav_forward_stack.is_empty()
    }

    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(prev) = self.nav_back_stack.pop() else {
            return;
        };
        let cur = self.nav.clone();
        self.nav_forward_stack.push(cur);
        self.navigate_internal(prev, false, cx);
    }

    pub(crate) fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.nav_forward_stack.pop() else {
            return;
        };
        let cur = self.nav.clone();
        self.nav_back_stack.push(cur);
        self.navigate_internal(next, false, cx);
    }

    pub(crate) fn navigate(&mut self, target: NavView, cx: &mut Context<Self>) {
        self.navigate_internal(target, true, cx);
    }

    fn navigate_internal(&mut self, target: NavView, push_history: bool, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.drag = None;
        if self
            .picking_playlist_icon
            .is_some_and(|ix| target != NavView::Playlist(ix))
        {
            self.picking_playlist_icon = None;
        }
        if let Some(cp) = &self.color_picker
            && matches!(
                cp.target,
                ColorPickerTarget::PlaylistGradientStart(ix)
                    | ColorPickerTarget::PlaylistGradientEnd(ix)
                    if target != NavView::Playlist(ix)
            )
        {
            self.color_picker = None;
            if self.active_input == Some(ActiveInput::ColorHex) {
                self.active_input = None;
            }
        }
        if let ActiveInput::PlaylistName(ix) =
            &self.active_input.clone().unwrap_or(ActiveInput::Search)
            && self.active_input == Some(ActiveInput::PlaylistName(*ix))
            && target != NavView::Playlist(*ix)
        {
            self.finish_playlist_rename(*ix);
        }
        if target == NavView::Lyrics {
            if self.nav != NavView::Lyrics {
                self.last_non_lyrics_view = self.nav.clone();
            }
            self.lyrics_anim.snap_next_frame();
        } else {
            self.last_non_lyrics_view = target.clone();
        }
        if self.nav != target {
            if push_history {
                self.nav_back_stack.push(self.nav.clone());
                if self.nav_back_stack.len() > 64 {
                    self.nav_back_stack.remove(0);
                }
                self.nav_forward_stack.clear();
            }
            self.nav = target.clone();
            if target == NavView::Queue {
                self.scroll_queue_to_current();
            } else {
                self.reset_library_scroll();
            }
        }
        cx.notify();
    }

    pub(crate) fn scroll_queue_to_current(&mut self) {
        if let Some(cur) = self.current {
            self.playlist_scroll
                .scroll_to_item(cur, gpui::ScrollStrategy::Center);
        } else {
            self.playlist_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(0.)));
        }
        self.playlist_smooth.sync();
    }

    pub(crate) fn open_track_info(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.show_settings = false;
        self.info_modal = Some(InfoModalState::Loading(path.clone()));
        self.info_smooth.handle.set_offset(point(px(0.), px(0.)));
        self.info_smooth.sync();
        cx.notify();

        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read_info(&path) }
        });
        cx.spawn(async move |this, cx| {
            let info = task.await;
            this.update(cx, |this, cx| {
                if matches!(&this.info_modal, Some(InfoModalState::Loading(p)) if p == &path) {
                    this.info_modal = Some(InfoModalState::Ready(Box::new(info)));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_track_info(&mut self, cx: &mut Context<Self>) {
        if self.info_modal.take().is_some() {
            cx.notify();
        }
    }

    fn toggle_track_info_current(&mut self, cx: &mut Context<Self>) {
        if self.info_modal.is_some() {
            self.close_track_info(cx);
        } else if let Some(path) = self.playing_track_path() {
            self.open_track_info(path, cx);
        }
    }

    pub(crate) fn reset_library_scroll(&mut self) {
        self.library_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.library_smooth.sync();
        self.grid_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.grid_smooth.sync();
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveInput::PlaylistName(ix)) = self.active_input {
            self.finish_playlist_rename(ix);
        }
        if self.nav == NavView::Lyrics {
            self.navigate(self.last_non_lyrics_view.clone(), cx);
        }
        self.search_edit.select_all();
        self.active_input = Some(ActiveInput::Search);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.search_query.is_empty() || !self.search_edit.text().is_empty() {
            self.search_edit.clear();
            self.search_query.clear();
            *self.search_layout.borrow_mut() = Default::default();
            self.invalidate_search_cache();
            self.reset_library_scroll();
            cx.notify();
        }
    }

    pub(crate) fn search_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ActiveInput::PlaylistName(ix)) = self.active_input {
            self.finish_playlist_rename(ix);
        }
        let was_focused = self.active_input == Some(ActiveInput::Search);
        self.active_input = Some(ActiveInput::Search);
        window.focus(&self.focus_handle, cx);
        let at = self
            .search_layout
            .borrow()
            .index_at(f32::from(ev.position.x));
        if let Some(i) = at {
            match ev.click_count {
                0 | 1 => {
                    self.search_edit.set_cursor(i, ev.modifiers.shift);
                    self.dragging = Some(SliderKind::SearchSelect);
                }
                2 => self.search_edit.select_word_at(i),
                _ => self.search_edit.select_all(),
            }
        } else if !was_focused {
            self.search_edit
                .set_cursor(self.search_edit.text().len(), false);
        }
        cx.notify();
    }

    /// Open the name editor for playlist ix, with the whole name selected.
    fn begin_playlist_rename(&mut self, ix: usize) {
        if let Some(ActiveInput::PlaylistName(cur)) = self.active_input
            && cur != ix
        {
            self.finish_playlist_rename(cur);
        }
        let Some(pl) = self.library_store.playlists.get(ix) else {
            return;
        };
        *self.rename_layout.borrow_mut() = Default::default();
        self.rename_edit = Some(text_edit::TextEdit::new_selected(&pl.name, 80));
        self.active_input = Some(ActiveInput::PlaylistName(ix));
    }

    /// Accept the typed name. A blank name keeps the old one.
    fn finish_playlist_rename(&mut self, ix: usize) {
        if let Some(edit) = self.rename_edit.take()
            && let Some(pl) = self.library_store.playlists.get_mut(ix)
        {
            let name = edit.text().trim();
            if !name.is_empty() && name != pl.name {
                pl.name = name.to_string();
                self.library_dirty = true;
            }
        }
        if self.active_input == Some(ActiveInput::PlaylistName(ix)) {
            self.active_input = None;
        }
    }

    /// Mouse press in the name field: place the caret (shift extends the
    /// selection) and start drag-selecting; double-click selects a word,
    /// triple-click everything.
    pub(crate) fn rename_mouse_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let at = self
            .rename_layout
            .borrow()
            .index_at(f32::from(ev.position.x));
        let (Some(i), Some(edit)) = (at, self.rename_edit.as_mut()) else {
            return;
        };
        match ev.click_count {
            0 | 1 => {
                edit.set_cursor(i, ev.modifiers.shift);
                self.dragging = Some(SliderKind::TextSelect);
            }
            2 => edit.select_word_at(i),
            _ => edit.select_all(),
        }
        cx.notify();
    }

    /// Throw the typed name away.
    fn cancel_playlist_rename(&mut self) {
        self.rename_edit = None;
        if self.dragging == Some(SliderKind::TextSelect) {
            self.dragging = None;
        }
        if matches!(self.active_input, Some(ActiveInput::PlaylistName(_))) {
            self.active_input = None;
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.active_input.clone() else {
            return;
        };
        let ks = &ev.keystroke;
        let key = ks.key.as_str();

        if let ActiveInput::Tag(ix) = input {
            self.tag_key_down(ix, ks, cx);
            cx.stop_propagation();
            return;
        }

        if let ActiveInput::PlaylistName(ix) = input {
            let Some(edit) = self.rename_edit.as_mut() else {
                self.active_input = None;
                return;
            };
            match edit.handle_key(ks) {
                EditOutcome::Commit => self.finish_playlist_rename(ix),
                EditOutcome::Cancel => self.cancel_playlist_rename(),
                EditOutcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                EditOutcome::Paste => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        edit.insert(text.trim());
                    }
                }
                EditOutcome::Changed | EditOutcome::Moved | EditOutcome::Ignored => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if input == ActiveInput::Search {
            let mut text_changed = false;
            match self.search_edit.handle_key(ks) {
                EditOutcome::Commit => {
                    self.active_input = None;
                    self.ensure_songs_cache();
                    let visible = self.cached_visible_song_indices().to_vec();
                    if !visible.is_empty()
                        && matches!(self.nav, NavView::Songs | NavView::Favorites)
                    {
                        if self.nav == NavView::Favorites {
                            self.play_favorites_list(&visible, 0, false, cx);
                        } else {
                            self.play_library_list(&visible, 0, cx);
                        }
                    }
                }
                EditOutcome::Cancel => {
                    if !self.search_query.is_empty() {
                        self.clear_search(cx);
                    } else {
                        self.active_input = None;
                    }
                }
                EditOutcome::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if self.search_edit.text() != self.search_query {
                        text_changed = true;
                    }
                }
                EditOutcome::Paste => {
                    if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text())
                        && self.search_edit.insert(pasted.trim())
                    {
                        text_changed = true;
                    }
                }
                EditOutcome::Changed => text_changed = true,
                EditOutcome::Moved | EditOutcome::Ignored => {}
            }
            if text_changed {
                self.search_query = self.search_edit.text().to_string();
                self.invalidate_search_cache();
                self.reset_library_scroll();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if key == "escape" {
            if let Some(cp) = self.color_picker.as_mut() {
                cp.hex_buf = color_picker::format_hex(cp.rgb());
            }
            self.active_input = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if key == "enter" {
            if let Some(raw) = self.color_picker.as_ref().map(|p| p.hex_buf.clone()) {
                if let Some(c) = color_picker::parse_hex(&raw) {
                    self.apply_color_picker_rgb(c, cx);
                } else if let Some(cp) = self.color_picker.as_mut() {
                    cp.hex_buf = color_picker::format_hex(cp.rgb());
                }
            }
            self.active_input = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if input == ActiveInput::ColorHex {
            let mut updated_hex: Option<String> = None;
            if let Some(cp) = self.color_picker.as_mut() {
                if key == "backspace" {
                    if ks.modifiers.control {
                        cp.hex_buf.clear();
                    } else {
                        cp.hex_buf.pop();
                    }
                    updated_hex = Some(cp.hex_buf.clone());
                } else if (ks.modifiers.control || ks.modifiers.platform)
                    && key.eq_ignore_ascii_case("v")
                {
                    if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let cleaned: String = pasted
                            .trim()
                            .chars()
                            .filter(|c| *c == '#' || c.is_ascii_hexdigit())
                            .take(7)
                            .collect();
                        if !cleaned.is_empty() {
                            cp.hex_buf = cleaned.to_ascii_uppercase();
                            updated_hex = Some(cp.hex_buf.clone());
                        }
                    }
                } else if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
                    let typed = ks
                        .key_char
                        .as_deref()
                        .or_else(|| (key.chars().count() == 1).then_some(key));
                    if let Some(s) = typed {
                        for ch in s.chars() {
                            if (ch == '#' && cp.hex_buf.is_empty())
                                || (ch.is_ascii_hexdigit() && cp.hex_buf.len() < 7)
                            {
                                cp.hex_buf.push(ch.to_ascii_uppercase());
                            }
                        }
                        updated_hex = Some(cp.hex_buf.clone());
                    }
                }
            } else {
                self.active_input = None;
                return;
            }
            if let Some(raw) = updated_hex {
                let digits = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
                if digits.len() == 6
                    && let Some(c) = color_picker::parse_hex(&raw)
                    && let Some(cp) = self.color_picker.as_mut()
                {
                    let target = cp.target;
                    let (h, s, v) = color_picker::rgb_to_hsv(c);
                    if s > 0.001 && v > 0.001 {
                        cp.h = h;
                    }
                    cp.s = s;
                    cp.v = v;
                    self.apply_color_to_target(target, c, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    // ---------- library management ----------

    pub(crate) fn prompt_add_library_folder(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add music folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(folders))) = receiver.await {
                this.update(cx, |this, cx| {
                    let mut added = false;
                    for folder in folders {
                        if !this.library_store.folders.contains(&folder) {
                            this.library_store.folders.push(folder);
                            added = true;
                        }
                    }
                    if added {
                        this.library_dirty = true;
                        this.rescan_library(cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn add_library_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.library_store.folders.contains(&folder) {
            self.library_store.folders.push(folder);
            self.library_dirty = true;
            self.rescan_library(cx);
        }
    }

    pub(crate) fn remove_library_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let before = self.library_store.folders.len();
        self.library_store.folders.retain(|f| f != folder);
        if self.library_store.folders.len() != before {
            self.library_dirty = true;
            self.rescan_library(cx);
        }
    }

    pub(crate) fn remove_standalone_from_library(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.library_store.standalone_files.retain(|p| p != path);
        self.library_dirty = true;
        self.rescan_library(cx);
    }

    pub(crate) fn manual_rescan_library(&mut self, cx: &mut Context<Self>) {
        metadata::clear_thumb_cache();
        for t in &mut self.library_tracks {
            t.thumb = None;
            t.thumb_key = None;
            t.no_art = false;
        }
        for cached in self.library_store.tag_cache.values_mut() {
            cached.thumb_key = None;
            cached.no_art = false;
        }
        self.invalidate_view_cache();
        self.rescan_library(cx);
    }

    /// Discover all audio files in watched folders + standalone files off the
    /// UI thread, prune stale cache entries, hydrate cached tags & disk
    /// thumbnails, then scan uncached text tags and missing covers in parallel.
    pub(crate) fn rescan_library(&mut self, cx: &mut Context<Self>) {
        self.library_scan_gen += 1;
        let scan_gen = self.library_scan_gen;
        let folders = self.library_store.folders.clone();
        let standalone = self.library_store.standalone_files.clone();
        let cache_snapshot = self.library_store.tag_cache.clone();

        if folders.is_empty() && standalone.is_empty() {
            self.library_tracks.clear();
            self.library_by_path.clear();
            if !self.library_store.tag_cache.is_empty() {
                self.library_store.tag_cache.clear();
                self.library_dirty = true;
            }
            self.invalidate_view_cache();
            cx.notify();
            return;
        }

        self.scanning_library += 1;
        cx.notify();

        let workers = worker_count();

        cx.spawn(async move |this, cx| {
            let discovered = cx
                .background_executor()
                .spawn(async move {
                    let mut paths = Vec::new();
                    let mut seen = HashSet::new();
                    for folder in &folders {
                        let mut found = Vec::new();
                        collect_audio_paths(folder, &mut found, 0);
                        for p in found {
                            if seen.insert(p.clone()) {
                                paths.push(p);
                            }
                        }
                    }
                    for file in &standalone {
                        if file.is_file() && is_audio_file(file) && seen.insert(file.clone()) {
                            paths.push(file.clone());
                        }
                    }

                    // Partition into cache hits vs files that need text-tag parsing.
                    let mut initial = Vec::with_capacity(paths.len());
                    let mut uncached = Vec::new();
                    for (order, path) in paths.into_iter().enumerate() {
                        let mut track = LibraryTrack::new(path.clone(), order);
                        if let Some(cached) = cache_snapshot.get(&path)
                            && let Some(stamp) = library::file_stamp(&path)
                            && cached.matches_stamp(stamp)
                        {
                            track.apply_tags(cached.to_basic());
                            track.thumb_key = cached.thumb_key;
                            track.no_art = cached.no_art;
                        } else {
                            uncached.push(path);
                        }
                        initial.push(track);
                    }
                    (initial, uncached, seen)
                })
                .await;

            let (initial, uncached, seen) = discovered;
            let finish_scanning = |this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                this.update(cx, |this, cx| {
                    this.scanning_library = this.scanning_library.saturating_sub(1);
                    cx.notify();
                })
                .ok();
            };

            let installed = this.update(cx, |this, cx| {
                if this.library_scan_gen != scan_gen {
                    this.scanning_library = this.scanning_library.saturating_sub(1);
                    return false;
                }
                // Prune deleted/removed files from `tag_cache` so library.json stays compact.
                let before_cache = this.library_store.tag_cache.len();
                this.library_store.tag_cache.retain(|p, _| seen.contains(p));
                if this.library_store.tag_cache.len() != before_cache {
                    this.library_dirty = true;
                }

                let mut old_thumbs: HashMap<PathBuf, Arc<gpui::Image>> = this
                    .library_tracks
                    .drain(..)
                    .filter_map(|t| Some((t.path, t.thumb?)))
                    .collect();
                this.library_by_path.clear();
                for (ix, mut track) in initial.into_iter().enumerate() {
                    track.own_art = this.library_store.own_art.contains(&track.path);
                    if track.thumb.is_none() {
                        track.thumb = old_thumbs.remove(&track.path);
                    }
                    this.library_by_path.insert(track.path.clone(), ix);
                    this.library_tracks.push(track);
                }
                for qt in &mut this.tracks {
                    if !qt.tags_loaded
                        && let Some(&ix) = this.library_by_path.get(&qt.path)
                        && this.library_tracks[ix].tags_loaded
                    {
                        let lt = &this.library_tracks[ix];
                        qt.title = lt.title.clone();
                        qt.artist = lt.artist.clone();
                        qt.album = lt.album.clone();
                        qt.duration = lt.duration;
                        if qt.thumb.is_none() {
                            qt.thumb = lt.thumb.clone();
                        }
                        qt.tags_loaded = true;
                    }
                }
                this.invalidate_view_cache();
                cx.notify();
                true
            });
            if !matches!(installed, Ok(true)) {
                return;
            }

            // Phase 1: parallel fast text-tag + duration scan (skips cover art bytes).
            let tag_batch_size = workers * 24;
            for super_batch in uncached.chunks(tag_batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|p| {
                                    let stamp = library::file_stamp(&p);
                                    let tags = metadata::read_tags_only(&p);
                                    (p, tags, stamp)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut parsed = Vec::with_capacity(super_batch.len());
                for task in tasks {
                    parsed.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        this.scanning_library = this.scanning_library.saturating_sub(1);
                        return false;
                    }
                    for (path, tags, stamp) in parsed {
                        if let Some(stamp) = stamp {
                            this.library_store
                                .tag_cache
                                .insert(path.clone(), CachedTags::from_basic(&tags, stamp));
                            this.library_dirty = true;
                        }
                        this.apply_tags_for_path(&path, tags);
                    }
                    this.invalidate_view_cache();
                    cx.notify();
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Text tags are all in: drop the "Scanning…" badge now.
            finish_scanning(&this, cx);

            // Phase 2a: hydrate thumbnails straight from the disk cache (`thumbs/<hash>.jpg`)
            // without opening any audio files or decoding/resizing cover images.
            let disk_groups: Vec<(u64, Vec<PathBuf>)> = this
                .read_with(cx, |this, _| {
                    let mut by_key: HashMap<u64, Vec<PathBuf>> = HashMap::new();
                    for track in &this.library_tracks {
                        if track.thumb.is_none()
                            && let Some(key) = track.thumb_key
                        {
                            by_key.entry(key).or_default().push(track.path.clone());
                        }
                    }
                    by_key.into_iter().collect()
                })
                .unwrap_or_default();

            let disk_batch_size = workers * 24;
            for super_batch in disk_groups.chunks(disk_batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .filter_map(|(key, paths)| {
                                    let img = metadata::load_disk_thumb(key)?;
                                    Some((key, paths, img))
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut hydrated = Vec::new();
                for task in tasks {
                    hydrated.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    if !hydrated.is_empty() {
                        for (key, paths, thumb) in hydrated {
                            for path in paths {
                                this.apply_thumb_for_path(&path, key, thumb.clone(), false);
                            }
                        }
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2b: scan remaining uncached covers in parallel, grouped by
            // `(folder, album)`. If the first track of an album lacks art, fall
            // back to subsequent tracks in that album before marking it art-less.
            let (album_groups, standalone_thumbs) = this
                .read_with(cx, |this, _| {
                    let mut groups: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
                    let mut singles = Vec::new();
                    for track in &this.library_tracks {
                        if track.thumb.is_some() || track.no_art {
                            continue;
                        }
                        match (track.path.parent(), track.album.as_ref()) {
                            (Some(dir), Some(album)) if !track.own_art => {
                                groups
                                    .entry((dir.to_path_buf(), album.to_lowercase()))
                                    .or_default()
                                    .push(track.path.clone());
                            }
                            _ => singles.push(track.path.clone()),
                        }
                    }
                    let album_lists: Vec<Vec<PathBuf>> = groups.into_values().collect();
                    (album_lists, singles)
                })
                .unwrap_or_default();

            // Cap concurrent full-image decodes to 3 threads so multi-megapixel
            // embedded covers don't spike RAM by hundreds of MB on 12+ core CPUs.
            let img_workers = workers.min(3);
            let rep_batch_size = img_workers * 6;
            for super_batch in album_groups.chunks(rep_batch_size) {
                let sub_size = super_batch.len().div_ceil(img_workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|members| {
                                    // Try track 1 first; if it lacks art, check remaining members.
                                    let found = members
                                        .iter()
                                        .find_map(|p| metadata::read_thumb_with_key(p));
                                    (members, found)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut scanned = Vec::new();
                for task in tasks {
                    scanned.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    let mut any_thumb = false;
                    for (members, found) in scanned {
                        match found {
                            Some((key, thumb)) => {
                                any_thumb = true;
                                for path in members {
                                    this.apply_thumb_for_path(&path, key, thumb.clone(), true);
                                }
                            }
                            None => {
                                for path in members {
                                    this.mark_no_art_for_path(&path);
                                }
                            }
                        }
                    }
                    if any_thumb {
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2c: tracks without an album tag (singles in shared folders).
            let single_batch_size = img_workers * 8;
            for super_batch in standalone_thumbs.chunks(single_batch_size) {
                let sub_size = super_batch.len().div_ceil(img_workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|p| {
                                    let found = metadata::read_thumb_with_key(&p);
                                    (p, found)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut scanned = Vec::new();
                for task in tasks {
                    scanned.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    let mut any_thumb = false;
                    for (path, found) in scanned {
                        match found {
                            Some((key, thumb)) => {
                                any_thumb = true;
                                this.apply_thumb_for_path(&path, key, thumb, true);
                            }
                            None => this.mark_no_art_for_path(&path),
                        }
                    }
                    if any_thumb {
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2d: prune orphaned thumbnail files on disk.
            if let Ok(live_keys) = this.read_with(cx, |this, _| {
                this.library_store
                    .tag_cache
                    .values()
                    .filter_map(|c| c.thumb_key)
                    .collect::<HashSet<u64>>()
            }) {
                cx.background_executor()
                    .spawn(async move {
                        metadata::prune_disk_thumbs(&live_keys);
                    })
                    .detach();
            }
        })
        .detach();
    }

    fn apply_thumb_for_path(
        &mut self,
        path: &Path,
        key: u64,
        thumb: Arc<gpui::Image>,
        persist_key: bool,
    ) {
        if let Some(&ix) = self.library_by_path.get(path) {
            self.library_tracks[ix].thumb = Some(thumb.clone());
            self.library_tracks[ix].thumb_key = Some(key);
            self.library_tracks[ix].no_art = false;
        }
        if persist_key
            && let Some(cached) = self.library_store.tag_cache.get_mut(path)
            && (cached.thumb_key != Some(key) || cached.no_art)
        {
            cached.thumb_key = Some(key);
            cached.no_art = false;
            self.library_dirty = true;
        }
        for qt in this_queue_matches(&mut self.tracks, path) {
            if qt.thumb.is_none() {
                qt.thumb = Some(thumb.clone());
            }
        }
    }

    fn mark_no_art_for_path(&mut self, path: &Path) {
        if let Some(&ix) = self.library_by_path.get(path) {
            self.library_tracks[ix].no_art = true;
        }
        if let Some(cached) = self.library_store.tag_cache.get_mut(path)
            && (!cached.no_art || cached.thumb_key.is_some())
        {
            cached.no_art = true;
            cached.thumb_key = None;
            self.library_dirty = true;
        }
    }

    fn apply_tags_for_path(&mut self, path: &Path, tags: metadata::BasicTags) {
        for (ix, qt) in self.tracks.iter_mut().enumerate() {
            if qt.path == path {
                qt.apply_tags(&tags);
                if self.current == Some(ix) && self.duration.is_none() && qt.duration.is_some() {
                    self.duration = qt.duration;
                }
            }
        }
        if let Some(&lib_ix) = self.library_by_path.get(path) {
            self.library_tracks[lib_ix].apply_tags(tags);
        }
    }

    pub(crate) fn mark_library_dirty(&mut self) {
        self.library_dirty = true;
    }

    pub(crate) fn invalidate_view_cache(&mut self) {
        self.view_cache.songs_dirty = true;
        self.view_cache.albums_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
    }

    pub(crate) fn invalidate_search_cache(&mut self) {
        self.view_cache.songs_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
    }

    pub(crate) fn invalidate_songs_cache(&mut self) {
        self.view_cache.songs_dirty = true;
    }

    pub(crate) fn invalidate_playlist_cache(&mut self) {
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
    }

    fn ensure_songs_cache(&mut self) {
        if !self.view_cache.songs_dirty {
            return;
        }
        let sort = self.settings.song_sort;
        let asc = self.settings.song_sort_asc;
        let query = &self.search_query;

        let mut songs: Vec<usize> = self
            .library_tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| library::matches_query(t, query))
            .map(|(i, _)| i)
            .collect();
        library::sort_track_indices(&self.library_tracks, &mut songs, sort, asc);

        let favorites: Vec<usize> = songs
            .iter()
            .copied()
            .filter(|&ix| {
                self.library_store
                    .favorites
                    .contains(&self.library_tracks[ix].path)
            })
            .collect();

        self.view_cache.songs = songs;
        self.view_cache.favorites = favorites;
        self.view_cache.songs_dirty = false;
    }

    fn ensure_view_cache(&mut self) {
        if matches!(self.nav, NavView::Songs | NavView::Favorites) {
            self.ensure_songs_cache();
        }

        if matches!(self.nav, NavView::Albums | NavView::AlbumDetail(_)) {
            if self.view_cache.albums_dirty {
                self.view_cache.all_albums = library::group_albums(&self.library_tracks, "");
                self.view_cache.albums_dirty = false;
                self.view_cache.albums_filter_dirty = true;
            }
            if self.view_cache.albums_filter_dirty {
                self.view_cache.filtered_albums = (!self.search_query.trim().is_empty())
                    .then(|| library::group_albums(&self.library_tracks, &self.search_query));
                self.view_cache.albums_filter_dirty = false;
            }
        }

        if matches!(self.nav, NavView::Artists | NavView::ArtistDetail(_)) {
            if self.view_cache.artists_dirty {
                self.view_cache.all_artists = library::group_artists(&self.library_tracks, "");
                self.view_cache.artists_dirty = false;
                self.view_cache.artists_filter_dirty = true;
            }
            if self.view_cache.artists_filter_dirty {
                self.view_cache.filtered_artists = (!self.search_query.trim().is_empty())
                    .then(|| library::group_artists(&self.library_tracks, &self.search_query));
                self.view_cache.artists_filter_dirty = false;
            }
        }

        if self.view_cache.playlist_grids_dirty {
            self.view_cache.playlist_grid_thumbs = self
                .library_store
                .playlists
                .iter()
                .map(|pl| {
                    if pl.cover_mode == PlaylistCoverMode::Grid {
                        library::collect_playlist_grid_thumbs(
                            &pl.tracks,
                            &self.library_by_path,
                            &self.library_tracks,
                        )
                    } else {
                        Vec::new()
                    }
                })
                .collect();
            self.view_cache.playlist_grids_dirty = false;
        }

        if let NavView::Playlist(pl_ix) = self.nav {
            let needs_rebuild = self.view_cache.playlist_dirty
                || self
                    .view_cache
                    .playlist
                    .as_ref()
                    .is_none_or(|cached| cached.pl_ix != pl_ix);
            if needs_rebuild {
                self.view_cache.playlist =
                    self.library_store.playlists.get(pl_ix).map(|playlist| {
                        let all_paths = playlist.tracks.clone();
                        let total_count = all_paths.len();
                        let query = &self.search_query;
                        let mut rows = Vec::with_capacity(all_paths.len());
                        let mut visible_paths = Vec::with_capacity(all_paths.len());
                        let mut total_duration = Duration::ZERO;

                        for (orig_ix, path) in all_paths.iter().enumerate() {
                            let lib_ix = self.library_by_path.get(path).copied();
                            let matches = match lib_ix {
                                Some(ix) => library::matches_query(&self.library_tracks[ix], query),
                                None => {
                                    let tmp = LibraryTrack::new(path.clone(), orig_ix);
                                    library::matches_query(&tmp, query)
                                }
                            };
                            if !matches {
                                continue;
                            }
                            if let Some(ix) = lib_ix
                                && let Some(d) = self.library_tracks[ix].duration
                            {
                                total_duration += d;
                            }
                            visible_paths.push(path.clone());
                            rows.push(PlaylistRowRef {
                                orig_ix,
                                lib_ix,
                                fallback_path: path.clone(),
                            });
                        }

                        PlaylistViewCache {
                            pl_ix,
                            total_count,
                            total_duration,
                            visible_paths,
                            rows,
                        }
                    });
                self.view_cache.playlist_dirty = false;
            }
        }
    }

    pub(crate) fn cached_visible_song_indices(&self) -> &[usize] {
        if self.nav == NavView::Favorites {
            &self.view_cache.favorites
        } else {
            &self.view_cache.songs
        }
    }

    pub(crate) fn set_song_sort(&mut self, sort: SongSort, cx: &mut Context<Self>) {
        if self.settings.song_sort == sort {
            self.settings.song_sort_asc = !self.settings.song_sort_asc;
        } else {
            self.settings.song_sort = sort;
            self.settings.song_sort_asc = true;
        }
        self.invalidate_songs_cache();
        self.reset_library_scroll();
        cx.notify();
    }

    pub(crate) fn toggle_favorite_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let added = if self.library_store.favorites.remove(path) {
            false
        } else {
            self.library_store.favorites.insert(path.to_path_buf());
            true
        };
        if self.queue_source == QueueSource::Favorites {
            if added {
                if !self.tracks.iter().any(|t| !t.transient && t.path == path) {
                    self.append_live_queue_path(path.to_path_buf(), cx);
                }
            } else {
                self.remove_live_queue_path(path);
            }
        }
        self.library_dirty = true;
        self.invalidate_songs_cache();
        cx.notify();
    }

    fn toggle_favorite_current(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.playing_track_path() {
            self.toggle_favorite_path(&path, cx);
        }
    }

    pub(crate) fn playing_track_path(&self) -> Option<PathBuf> {
        self.current
            .and_then(|c| self.tracks.get(c))
            .map(|t| t.path.clone())
    }

    // ---------- user playlists ----------

    fn preload_playlist_custom_covers(&mut self, cx: &mut Context<Self>) {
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

    pub(crate) fn create_playlist(
        &mut self,
        initial_tracks: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        let ix = self.library_store.playlists.len();
        let name = format!("Playlist {}", ix + 1);
        self.library_store.playlists.push(UserPlaylist {
            name,
            icon: PlaylistIcon::ListMusic,
            gradient: PlaylistGradient::Accent,
            cover_mode: PlaylistCoverMode::Icon,
            tracks: initial_tracks.unwrap_or_default(),
        });
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        self.picking_playlist_icon = None;
        self.nav = NavView::Playlist(ix);
        self.last_non_lyrics_view = NavView::Playlist(ix);
        self.begin_playlist_rename(ix);
        cx.notify();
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
            let (start, end) = gradient.stops(p.accent, p.row_active);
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
            let (start, end) = pl.gradient.stops(p.accent, p.row_active);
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

    // ---------- colour picker ----------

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

    fn apply_color_to_target(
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
                    let (cur_start, cur_end) = pl.gradient.stops(p.accent, p.row_active);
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

    pub(crate) fn start_renaming_playlist(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ix < self.library_store.playlists.len() {
            self.begin_playlist_rename(ix);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn duplicate_playlist(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(orig) = self.library_store.playlists.get(ix).cloned() else {
            return;
        };
        let base = if orig.name.trim().is_empty() {
            format!("Playlist {}", ix + 1)
        } else {
            orig.name
        };
        let new_ix = self.library_store.playlists.len();
        self.library_store.playlists.push(UserPlaylist {
            name: format!("{base} (Copy)"),
            icon: orig.icon,
            gradient: orig.gradient,
            cover_mode: orig.cover_mode,
            tracks: orig.tracks,
        });
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        self.picking_playlist_icon = None;
        self.nav = NavView::Playlist(new_ix);
        self.last_non_lyrics_view = NavView::Playlist(new_ix);
        cx.notify();
    }

    pub(crate) fn delete_playlist(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.library_store.playlists.len() {
            return;
        }
        self.library_store.playlists.remove(ix);
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        match self.queue_source {
            QueueSource::Playlist(cur) if cur == ix => self.queue_source = QueueSource::None,
            QueueSource::Playlist(cur) if cur > ix => {
                self.queue_source = QueueSource::Playlist(cur - 1)
            }
            _ => {}
        }
        match self.picking_playlist_icon {
            Some(cur) if cur == ix => self.picking_playlist_icon = None,
            Some(cur) if cur > ix => self.picking_playlist_icon = Some(cur - 1),
            _ => {}
        }
        if let Some(cp) = self.color_picker.as_mut() {
            match cp.target {
                ColorPickerTarget::PlaylistGradientStart(cur)
                | ColorPickerTarget::PlaylistGradientEnd(cur)
                    if cur == ix =>
                {
                    self.color_picker = None;
                }
                ColorPickerTarget::PlaylistGradientStart(cur) if cur > ix => {
                    cp.target = ColorPickerTarget::PlaylistGradientStart(cur - 1);
                }
                ColorPickerTarget::PlaylistGradientEnd(cur) if cur > ix => {
                    cp.target = ColorPickerTarget::PlaylistGradientEnd(cur - 1);
                }
                _ => {}
            }
        }
        match self.active_input {
            Some(ActiveInput::PlaylistName(cur)) if cur == ix => self.cancel_playlist_rename(),
            Some(ActiveInput::PlaylistName(cur)) if cur > ix => {
                self.active_input = Some(ActiveInput::PlaylistName(cur - 1));
            }
            _ => {}
        }
        match self.nav {
            NavView::Playlist(cur) if cur == ix => self.nav = NavView::Songs,
            NavView::Playlist(cur) if cur > ix => self.nav = NavView::Playlist(cur - 1),
            _ => {}
        }
        match self.last_non_lyrics_view {
            NavView::Playlist(cur) if cur == ix => self.last_non_lyrics_view = NavView::Songs,
            NavView::Playlist(cur) if cur > ix => {
                self.last_non_lyrics_view = NavView::Playlist(cur - 1);
            }
            _ => {}
        }
        let fix_stack = |stack: &mut Vec<NavView>| {
            stack.retain_mut(|v| match v {
                NavView::Playlist(cur) if *cur == ix => false,
                NavView::Playlist(cur) if *cur > ix => {
                    *cur -= 1;
                    true
                }
                _ => true,
            });
        };
        fix_stack(&mut self.nav_back_stack);
        fix_stack(&mut self.nav_forward_stack);
        cx.notify();
    }

    pub(crate) fn add_path_to_playlist(
        &mut self,
        pl_ix: usize,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            pl.tracks.push(path.clone());
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            if self.queue_source == QueueSource::Playlist(pl_ix) {
                self.append_live_queue_path(path, cx);
            }
            cx.notify();
        }
    }

    /// Toggle whether `path` is present in playlist `pl_ix` (adds if absent,
    /// removes if already present). Used by the right-click playlist list.
    pub(crate) fn toggle_path_in_playlist(
        &mut self,
        pl_ix: usize,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(existing_ix) = self
            .library_store
            .playlists
            .get(pl_ix)
            .and_then(|pl| pl.tracks.iter().rposition(|p| p == &path))
        else {
            self.add_path_to_playlist(pl_ix, path, cx);
            return;
        };
        self.remove_from_user_playlist(pl_ix, existing_ix, cx);
    }

    pub(crate) fn remove_from_user_playlist(
        &mut self,
        pl_ix: usize,
        row_ix: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix)
            && row_ix < pl.tracks.len()
        {
            let removed = pl.tracks.remove(row_ix);
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            if self.queue_source == QueueSource::Playlist(pl_ix) {
                self.remove_live_queue_path(&removed);
            }
            cx.notify();
        }
    }

    pub(crate) fn move_user_playlist_track(
        &mut self,
        pl_ix: usize,
        from: usize,
        gap: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self.library_store.playlists.get_mut(pl_ix) else {
            return;
        };
        let len = pl.tracks.len();
        if from >= len || gap > len || gap == from || gap == from + 1 {
            return;
        }
        let to = if gap > from { gap - 1 } else { gap };
        let item = pl.tracks.remove(from);
        pl.tracks.insert(to, item);
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        if self.queue_source == QueueSource::Playlist(pl_ix)
            && self.tracks.len() == len
            && !self.tracks.iter().any(|t| t.transient)
        {
            let q_item = self.tracks.remove(from);
            self.tracks.insert(to, q_item);
            self.current = self.current.map(|c| shifted_index(c, from, to));
        }
        cx.notify();
    }

    /// Append a newly favorited or added playlist song to the active queue so
    /// live playback and shuffle pick it up immediately.
    fn append_live_queue_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let track = self.make_queue_track(path);
        let need_tags = (!track.tags_loaded).then(|| (track.id, track.path.clone()));
        self.tracks.push(track);
        if self.current.is_none() {
            self.current = Some(0);
        }
        if let Some(item) = need_tags {
            self.load_queue_tags(vec![item], cx);
        }
    }

    /// Remove a track from the live queue when unfavorited or deleted from the
    /// currently playing playlist (if it is currently playing, mark it
    /// transient so it finishes smoothly and drops when playback advances).
    fn remove_live_queue_path(&mut self, path: &Path) {
        let non_current_ix = self
            .tracks
            .iter()
            .enumerate()
            .position(|(i, t)| !t.transient && t.path == path && self.current != Some(i));
        if let Some(ix) = non_current_ix {
            let removed_id = self.tracks[ix].id;
            self.up_next_queue.retain(|&id| id != removed_id);
            self.history.retain(|&id| id != removed_id);
            self.forward.retain(|&id| id != removed_id);
            self.tracks.remove(ix);
            if let Some(c) = self.current
                && ix < c
            {
                self.current = Some(c - 1);
            }
        } else if let Some(cur) = self.current
            && self
                .tracks
                .get(cur)
                .is_some_and(|t| !t.transient && t.path == path)
        {
            self.tracks[cur].transient = true;
        }
    }

    // ---------- library -> queue playback bridges ----------

    fn make_queue_track(&mut self, path: PathBuf) -> Track {
        let id = self.next_track_id;
        self.next_track_id += 1;
        if let Some(&lib_ix) = self.library_by_path.get(&path) {
            Track::from_library(id, &self.library_tracks[lib_ix])
        } else {
            Track::new(id, path)
        }
    }

    pub(crate) fn play_visible_library(&mut self, shuffle: bool, cx: &mut Context<Self>) {
        self.ensure_songs_cache();
        let visible = self.cached_visible_song_indices().to_vec();
        if visible.is_empty() {
            return;
        }
        if self.nav == NavView::Favorites {
            self.play_favorites_list(&visible, 0, shuffle, cx);
        } else if shuffle {
            self.shuffle_library_list(&visible, cx);
        } else {
            self.play_library_list(&visible, 0, cx);
        }
    }

    pub(crate) fn play_favorites_list(
        &mut self,
        lib_indices: &[usize],
        start_row: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.replace_queue_and_play(paths, start_row, shuffle, QueueSource::Favorites, cx);
    }

    pub(crate) fn play_library_list(
        &mut self,
        lib_indices: &[usize],
        start_row: usize,
        cx: &mut Context<Self>,
    ) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.replace_queue_and_play(paths, start_row, false, QueueSource::None, cx);
    }

    pub(crate) fn shuffle_library_list(&mut self, lib_indices: &[usize], cx: &mut Context<Self>) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.replace_queue_and_play(paths, 0, true, QueueSource::None, cx);
    }

    pub(crate) fn play_playlist(
        &mut self,
        pl_ix: usize,
        paths: &[PathBuf],
        start_ix: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.replace_queue_and_play(
            paths.to_vec(),
            start_ix,
            shuffle,
            QueueSource::Playlist(pl_ix),
            cx,
        );
    }

    /// Play the playlist page's songs from the top, or shuffled. Like its
    /// rows, this follows the filter typed in the search box.
    pub(crate) fn play_open_playlist(
        &mut self,
        pl_ix: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(paths) = self
            .view_cache
            .playlist
            .as_ref()
            .filter(|c| c.pl_ix == pl_ix)
            .map(|c| c.visible_paths.clone())
        {
            self.play_playlist(pl_ix, &paths, 0, shuffle, cx);
        }
    }

    pub(crate) fn play_single_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(ix) = self.tracks.iter().position(|t| t.path == path) {
            self.play_index(ix, cx);
        } else {
            let inserted = self.queue_path_next(path, cx);
            self.play_index(inserted, cx);
        }
    }

    fn replace_queue_and_play(
        &mut self,
        paths: Vec<PathBuf>,
        start_ix: usize,
        force_shuffle: bool,
        source: QueueSource,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.queue_scan_gen += 1;
        self.queue_source = source;
        self.tracks.clear();
        self.history.clear();
        self.forward.clear();
        self.up_next_queue.clear();
        self.drag = None;
        for path in paths {
            let track = self.make_queue_track(path);
            self.tracks.push(track);
        }
        let uncached: Vec<(u64, PathBuf)> = self
            .tracks
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_queue_tags(uncached, cx);

        if force_shuffle {
            self.shuffle = true;
        }
        let first = if force_shuffle {
            self.rng.below(self.tracks.len())
        } else {
            start_ix.min(self.tracks.len() - 1)
        };
        self.current = None;
        self.play_index(first, cx);
        self.scroll_queue_to_current();
    }

    pub(crate) fn enqueue_library_indices(
        &mut self,
        lib_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.enqueue_paths(paths, cx);
    }

    /// Add tracks to the user's "Up next" queue so they play in order right
    /// after the current song (and any previously queued tracks), even when
    /// Shuffle is enabled or a large Library queue is loaded.
    pub(crate) fn enqueue_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let was_empty = self.tracks.is_empty();
        // Insert right after the current track and any existing Up Next items.
        let mut insert_at = if was_empty {
            0
        } else {
            let mut after = self.current.map_or(self.tracks.len(), |c| c + 1);
            for &id in &self.up_next_queue {
                if let Some(pos) = self.tracks.iter().position(|t| t.id == id) {
                    after = after.max(pos + 1);
                }
            }
            after.min(self.tracks.len())
        };

        let mut uncached = Vec::new();
        for path in paths {
            let mut t = self.make_queue_track(path);
            t.transient = !was_empty;
            let id = t.id;
            if !t.tags_loaded {
                uncached.push((id, t.path.clone()));
            }
            self.tracks.insert(insert_at, t);
            if let Some(c) = self.current
                && insert_at <= c
            {
                self.current = Some(c + 1);
            }
            if !was_empty {
                self.up_next_queue.push(id);
            }
            insert_at += 1;
        }
        if was_empty && self.current.is_none() {
            self.current = Some(0);
        }
        self.load_queue_tags(uncached, cx);
        cx.notify();
    }

    /// Insert a track directly after the currently playing song and mark it to
    /// play very next. Returns the inserted index in `self.tracks`.
    pub(crate) fn queue_path_next(&mut self, path: PathBuf, cx: &mut Context<Self>) -> usize {
        let had_current = self.current.is_some();
        let insert_at = self.current.map_or(0, |c| (c + 1).min(self.tracks.len()));
        let mut track = self.make_queue_track(path);
        track.transient = had_current;
        let id = track.id;
        let need_tags = (!track.tags_loaded).then(|| (id, track.path.clone()));
        self.tracks.insert(insert_at, track);
        if !had_current {
            self.current = Some(insert_at);
        } else {
            self.up_next_queue.insert(0, id);
        }
        if let Some(item) = need_tags {
            self.load_queue_tags(vec![item], cx);
        }
        cx.notify();
        insert_at
    }

    // ---------- lyrics ----------

    pub(crate) fn lyrics(&self) -> Option<&Lyrics> {
        self.meta.as_ref()?.lyrics.as_ref().map(|l| &l.lyrics)
    }

    fn toggle_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Lyrics {
            let back = self.last_non_lyrics_view.clone();
            self.navigate(back, cx);
        } else {
            self.navigate(NavView::Lyrics, cx);
        }
    }

    fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Queue {
            self.navigate(NavView::Songs, cx);
        } else {
            self.navigate(NavView::Queue, cx);
        }
    }

    pub(crate) fn update_lyric_line(&mut self) {
        let pos = self.lyrics_position();
        let (line, count) = match self.lyrics() {
            Some(l @ Lyrics::Synced(lines)) => (l.line_at(pos), lines.len()),
            _ => (None, 0),
        };
        self.lyrics_anim.set_line(line, count);
    }

    fn live_position(&self) -> Duration {
        match &self.engine {
            Some(engine) if self.is_playing() => engine.position(),
            _ => self.position,
        }
    }

    fn lyrics_position(&self) -> Duration {
        shift(
            self.live_position(),
            self.lyrics_sync().offset(&self.settings),
        )
    }

    fn current_sweep(&self) -> Option<f32> {
        let sync = self.lyrics_sync();
        if !sync.karaoke(&self.settings) {
            return None;
        }
        let Some(Lyrics::Synced(lines)) = self.lyrics() else {
            return None;
        };
        let ix = self.lyrics_anim.current()?;
        let line = lines.get(ix)?;
        let next = lines.get(ix + 1).map(|l| l.time).or(self.duration);
        let chars = line.text.chars().count();
        Some(sweep::progress(
            self.lyrics_position(),
            line.time,
            next,
            chars,
            sync.pace(&self.settings),
        ))
    }

    fn sync_window_title(&mut self, window: &mut Window) {
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title = match track {
            Some(t) if self.active => match &t.artist {
                Some(artist) => format!("{} — {artist}", t.title),
                None => t.title.to_string(),
            },
            _ => APP_NAME.to_string(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    fn step_smooth_scroll(&mut self, window: &mut Window) {
        let mut moving = match self.nav {
            NavView::Queue => self.playlist_smooth.step(),
            NavView::Lyrics => self.lyrics_smooth.step(),
            NavView::Albums | NavView::Artists => self.grid_smooth.step(),
            _ => self.library_smooth.step(),
        };
        moving |= self.sidebar_smooth.step();
        if self.show_settings {
            moving |= self.settings_smooth.step();
        }
        if self.info_modal.is_some() {
            moving |= self.info_smooth.step();
        }
        if self.tag_editor.is_some() {
            moving |= self.editor_smooth.step();
        }
        if moving {
            window.request_animation_frame();
        }
    }

    fn step_lyrics(&mut self, window: &mut Window) {
        if self.nav != NavView::Lyrics {
            self.lyrics_bg.pause_clock();
            return;
        }
        self.lyrics_bg.sync_accent_fallback(palette().accent);
        for retired in self.lyrics_bg.step(self.is_playing()) {
            let _ = window.drop_image(retired);
        }
        if self.is_playing() {
            self.update_lyric_line();
        }
        let step = self.lyrics_anim.step();
        if step.scrolled {
            self.lyrics_smooth.sync();
        }
        let sweeping = self.is_playing() && self.current_sweep().is_some_and(|p| p < 1.);
        // Keep the blurred album-art background drifting smoothly while the
        // Lyrics view is open (full speed when playing, gentle ambient drift
        // when paused).
        let bg_moving = self.lyrics_bg.is_animating();
        if step.busy || sweeping || bg_moving {
            window.request_animation_frame();
        }
    }

    fn seek_to_lyric(&mut self, time: Duration, cx: &mut Context<Self>) {
        if !self.active {
            let Some(ix) = self.current else { return };
            self.play_index(ix, cx);
            if !self.active {
                return;
            }
        }
        self.seek_to(shift(time, -self.lyrics_sync().offset(&self.settings)), cx);
        if let Some(engine) = &self.engine
            && engine.is_paused()
        {
            engine.play();
        }
        self.update_lyric_line();
        cx.notify();
    }

    // ---------- queue & external file ingestion ----------

    fn add_queue_paths(&mut self, paths: Vec<PathBuf>, had_input: bool, cx: &mut Context<Self>) {
        let before = self.tracks.len();
        for path in paths {
            let t = self.make_queue_track(path);
            self.tracks.push(t);
        }
        let added = self.tracks.len() - before;
        if added == 0 {
            if had_input && self.status.is_none() {
                self.status = Some("No supported audio files found.".into());
            }
        } else if self.engine.is_some() {
            self.status = None;
        }
        let new_items = self.tracks[before..]
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_queue_tags(new_items, cx);
    }

    fn load_queue_tags(&mut self, items: Vec<(u64, PathBuf)>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let scan_gen = self.queue_scan_gen;
        let workers = worker_count();
        cx.spawn(async move |this, cx| {
            let batch_size = workers * 16;
            for super_batch in items.chunks(batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|(id, p)| (id, metadata::read_basic(&p)))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut results = HashMap::with_capacity(super_batch.len());
                for task in tasks {
                    for (id, tags) in task.await {
                        results.insert(id, tags);
                    }
                }

                let keep_going = this.update(cx, |this, cx| {
                    if this.queue_scan_gen != scan_gen {
                        return false;
                    }
                    for (ix, track) in this.tracks.iter_mut().enumerate() {
                        if let Some(tags) = results.remove(&track.id) {
                            track.apply_tags(&tags);
                            if this.current == Some(ix)
                                && this.duration.is_none()
                                && track.duration.is_some()
                            {
                                this.duration = track.duration;
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn prompt_add(&mut self, directories: bool, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some(
                if directories {
                    "Add folder"
                } else {
                    "Add files"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                this.update(cx, |this, cx| {
                    this.ingest_user_paths(paths, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Handle files/folders added via "Add files" or dropped from Explorer:
    /// directories become watched Library folders, standalone files are added
    /// to the Library (and to the Queue if currently viewing Queue).
    fn ingest_user_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let on_queue = self.nav == NavView::Queue;
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for p in paths {
            if p.is_dir() {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }

        let mut lib_changed = false;
        for dir in &dirs {
            if !self.library_store.folders.contains(dir) {
                self.library_store.folders.push(dir.clone());
                lib_changed = true;
            }
        }
        let mut valid_files = Vec::new();
        for f in &files {
            if f.is_file() && is_audio_file(f) {
                valid_files.push(f.clone());
                if !self.library_store.standalone_files.contains(f) {
                    self.library_store.standalone_files.push(f.clone());
                    lib_changed = true;
                }
            }
        }

        if dirs.is_empty() && valid_files.is_empty() {
            self.status = Some("No supported audio files found.".into());
            cx.notify();
            return;
        }
        if self.engine.is_some() {
            self.status = None;
        }

        if lib_changed {
            self.library_dirty = true;
            self.rescan_library(cx);
        }

        if on_queue {
            let to_scan = dirs.into_iter().chain(valid_files).collect::<Vec<_>>();
            cx.spawn(async move |this, cx| {
                let audio = cx
                    .background_executor()
                    .spawn(async move {
                        let mut out = Vec::new();
                        for p in to_scan {
                            collect_audio_paths(&p, &mut out, 0);
                        }
                        out
                    })
                    .await;
                this.update(cx, |this, cx| {
                    let had = !this.tracks.is_empty();
                    this.add_queue_paths(audio, true, cx);
                    if !had && !this.tracks.is_empty() && this.current.is_none() {
                        this.current = Some(0);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        } else if self.tracks.is_empty() && !valid_files.is_empty() {
            // Also queue dropped files if nothing was queued yet.
            self.enqueue_paths(valid_files, cx);
        }
        cx.notify();
    }

    pub(crate) fn clear_playlist(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.queue_scan_gen += 1;
        self.queue_source = QueueSource::None;
        self.tracks.clear();
        self.current = None;
        self.duration = None;
        self.meta = None;
        self.lyrics_bg
            .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
        self.context_menu = None;
        self.drag = None;
        self.history.clear();
        self.forward.clear();
        self.up_next_queue.clear();
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.playlist_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.playlist_smooth.sync();
        if self.engine.is_some() {
            self.status = None;
        }
        cx.notify();
    }

    pub(crate) fn remove_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tracks.len() {
            return;
        }
        let removed_id = self.tracks[ix].id;
        self.up_next_queue.retain(|&id| id != removed_id);
        self.history.retain(|&id| id != removed_id);
        self.forward.retain(|&id| id != removed_id);
        self.tracks.remove(ix);
        match self.current {
            Some(c) if c == ix => {
                self.stop(cx);
                self.meta = None;
                self.duration = None;
                self.lyrics_bg
                    .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
                self.lyrics_anim.reset();
                self.lyrics_smooth.sync();
                self.current = (!self.tracks.is_empty()).then(|| ix.min(self.tracks.len() - 1));
            }
            Some(c) if c > ix => self.current = Some(c - 1),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn play_next(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.current == Some(ix) {
            return;
        }
        let Some(id) = self.tracks.get(ix).map(|t| t.id) else {
            return;
        };
        let gap = self.current.map_or(0, |c| c + 1);
        self.up_next_queue.retain(|&q| q != id);
        self.up_next_queue.insert(0, id);
        self.move_track(ix, gap, cx);
        cx.notify();
    }

    pub(crate) fn move_track(&mut self, from: usize, gap: usize, cx: &mut Context<Self>) {
        let len = self.tracks.len();
        if from >= len || gap > len || gap == from || gap == from + 1 {
            return;
        }
        let to = if gap > from { gap - 1 } else { gap };
        let mut track = self.tracks.remove(from);
        track.transient = false;
        self.tracks.insert(to, track);
        self.current = self.current.map(|c| shifted_index(c, from, to));
        self.context_menu = None;
        cx.notify();
    }

    pub(crate) fn update_drop_gap(&mut self) {
        let len = self.tracks.len();
        let scroll = self.playlist_scroll.clone();
        self.update_drop_gap_for(len, &scroll);
    }

    pub(crate) fn update_drop_gap_for(&mut self, len: usize, scroll: &UniformListScrollHandle) {
        let scroll_y = -scroll.0.borrow().base_handle.offset().y;
        let Some(drag) = &mut self.drag else { return };
        drag.gap = drag.list.contains(&drag.pointer).then(|| {
            let content_y = drag.pointer.y - drag.list.top() + scroll_y;
            gap_at(f32::from(content_y), row_height(), len)
        });
    }

    fn step_autoscroll(&mut self, window: &mut Window) {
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

        let (scroll_handle, row_len, is_queue) = match self.nav {
            NavView::Playlist(pl_ix) => {
                let len = self
                    .library_store
                    .playlists
                    .get(pl_ix)
                    .map_or(0, |p| p.tracks.len());
                (self.library_scroll.clone(), len, false)
            }
            _ => (self.playlist_scroll.clone(), self.tracks.len(), true),
        };
        let handle = scroll_handle.0.borrow().base_handle.clone();
        let max = f32::from(handle.max_offset().y).max(0.);
        let old = -f32::from(handle.offset().y);
        let new = (old + velocity * dt).clamp(0., max);
        if new != old {
            handle.set_offset(point(px(0.), px(-new)));
            if is_queue {
                self.playlist_smooth.sync();
            } else {
                self.library_smooth.sync();
            }
            self.update_drop_gap_for(row_len, &scroll_handle);
        }
        window.request_animation_frame();
    }

    pub(crate) fn open_context_menu(
        &mut self,
        target: ContextTarget,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu { target, position });
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    // ---------- transport ----------

    fn ensure_engine(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        match AudioEngine::new() {
            Ok(engine) => {
                engine.set_volume(self.settings.volume);
                self.engine = Some(engine);
                self.status = None;
                true
            }
            Err(err) => {
                self.status = Some(format!("{err:#}").into());
                false
            }
        }
    }

    pub(crate) fn play_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.play_index_with(ix, true, true, cx);
    }

    fn play_index_with(
        &mut self,
        ix: usize,
        record: bool,
        clear_forward: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_engine() {
            cx.notify();
            return;
        }
        if ix >= self.tracks.len() {
            return;
        }

        // Consume a one-off "Play next" / "Add to queue" track once we move on,
        // so it doesn't linger and replay on every Repeat All loop.
        let mut ix = ix;
        if let Some(old) = self.current
            && old != ix
            && self.tracks.len() > 1
            && self.tracks.get(old).is_some_and(|t| t.transient)
        {
            let removed_id = self.tracks[old].id;
            self.history.retain(|&id| id != removed_id);
            self.forward.retain(|&id| id != removed_id);
            self.up_next_queue.retain(|&id| id != removed_id);
            self.tracks.remove(old);
            if old < ix {
                ix -= 1;
            }
            self.current = None;
        }

        let track = &self.tracks[ix];
        let track_id = track.id;
        let path = track.path.clone();
        let tag_duration = track.duration;
        let same_track = self.current == Some(ix) && self.meta.is_some();

        if clear_forward {
            self.forward.clear();
        }
        if self.current != Some(ix) {
            self.meta = None;
            if record
                && self.shuffle
                && let Some(leaving) = self.current.and_then(|c| self.tracks.get(c))
            {
                self.history.push(leaving.id);
                if self.history.len() > HISTORY_LIMIT {
                    self.history.remove(0);
                }
            }
        }
        let resume_pos = if self.current == Some(ix) {
            self.restored_resume_pos.take()
        } else {
            self.restored_resume_pos = None;
            None
        };
        self.tracks[ix].played = true;
        self.up_next_queue.retain(|&id| id != track_id);
        self.current = Some(ix);
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        if let Some(engine) = &self.engine {
            engine.set_track_gain(1.0);
        }

        let loaded = self.engine.as_ref().unwrap().load(&path);
        match loaded {
            Ok(duration) => {
                self.duration = duration.or(tag_duration);
                self.active = true;
                self.status = None;
                if let Some(pos) = resume_pos
                    && self.duration.is_none_or(|d| {
                        d > Duration::from_secs(2) && pos + Duration::from_secs(1) < d
                    })
                    && let Some(engine) = &self.engine
                    && engine.seek(pos).is_ok()
                {
                    self.position = pos;
                }
                if same_track {
                    self.sync_replay_gain();
                    self.update_lyric_line();
                } else {
                    self.load_metadata(track_id, path, cx);
                }
            }
            Err(err) => {
                self.duration = None;
                self.active = false;
                self.meta = None;
                self.lyrics_bg
                    .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
                self.status = Some(format!("{err:#}").into());
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_replay_gain(&self) {
        let Some(engine) = &self.engine else { return };
        let gain = if self.settings.replay_gain {
            self.meta
                .as_ref()
                .and_then(|m| m.replay_gain)
                .unwrap_or(1.0)
        } else {
            1.0
        };
        engine.set_track_gain(gain);
    }

    pub(crate) fn load_metadata(&mut self, track_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read(&path) }
        });
        cx.spawn(async move |this, cx| {
            let meta = task.await;
            this.update(cx, |this, cx| {
                let still_current = this
                    .current
                    .and_then(|c| this.tracks.get(c))
                    .is_some_and(|t| t.id == track_id);
                if still_current {
                    let next_bd = meta
                        .backdrop
                        .clone()
                        .unwrap_or_else(|| LyricsBackdrop::from_accent(palette().accent));
                    this.lyrics_bg.set_backdrop(next_bd);
                    this.meta = Some(meta);
                    this.sync_replay_gain();
                    this.lyrics_anim.reset();
                    this.lyrics_smooth.sync();
                    this.update_lyric_line();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.active {
            if let Some(engine) = &self.engine {
                if engine.is_paused() {
                    engine.play();
                } else {
                    engine.pause();
                }
                cx.notify();
            }
        } else if !self.tracks.is_empty() {
            self.play_index(self.current.unwrap_or(0), cx);
        } else if !self.library_tracks.is_empty() {
            // Pressing Play on an empty queue plays from whichever view is open.
            self.ensure_view_cache();
            match self.nav.clone() {
                NavView::Playlist(pl_ix) => {
                    if let Some(paths) = self
                        .library_store
                        .playlists
                        .get(pl_ix)
                        .map(|p| p.tracks.clone())
                        .filter(|p| !p.is_empty())
                    {
                        self.play_playlist(pl_ix, &paths, 0, self.shuffle, cx);
                    }
                }
                NavView::AlbumDetail(key) => {
                    if let Some(indices) = self
                        .view_cache
                        .all_albums
                        .iter()
                        .find(|a| a.key == key)
                        .map(|a| a.track_indices.clone())
                        .filter(|v| !v.is_empty())
                    {
                        if self.shuffle {
                            self.shuffle_library_list(&indices, cx);
                        } else {
                            self.play_library_list(&indices, 0, cx);
                        }
                    }
                }
                NavView::ArtistDetail(key) => {
                    if let Some(indices) = self
                        .view_cache
                        .all_artists
                        .iter()
                        .find(|a| a.key == key)
                        .map(|a| a.track_indices.clone())
                        .filter(|v| !v.is_empty())
                    {
                        if self.shuffle {
                            self.shuffle_library_list(&indices, cx);
                        } else {
                            self.play_library_list(&indices, 0, cx);
                        }
                    }
                }
                _ => self.play_visible_library(self.shuffle, cx),
            }
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.stop();
        }
        self.active = false;
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        cx.notify();
    }

    fn track_ended(&mut self, cx: &mut Context<Self>) {
        match self.current {
            Some(ix) if self.repeat == Repeat::One => self.play_index(ix, cx),
            _ => self.next(cx),
        }
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        let wrap = self.repeat != Repeat::Off;
        // Explicitly queued ("Play next" / "Add to queue") songs always play
        // first in order, regardless of whether Shuffle is enabled.
        while !self.up_next_queue.is_empty() {
            let id = self.up_next_queue.remove(0);
            if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                self.play_index_with(ix, true, false, cx);
                return;
            }
        }
        if self.shuffle {
            while let Some(id) = self.forward.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    self.play_index_with(ix, true, false, cx);
                    return;
                }
            }
        }
        let pick = if self.shuffle {
            let played: Vec<bool> = self.tracks.iter().map(|t| t.played).collect();
            match playback::shuffle_pick(&played, self.current, wrap, &mut self.rng) {
                ShufflePick::Play(ix) => Some(ix),
                ShufflePick::NewRound(ix) => {
                    self.tracks.iter_mut().for_each(|t| t.played = false);
                    Some(ix)
                }
                ShufflePick::Done => None,
            }
        } else {
            playback::next_in_order(self.current, self.tracks.len(), wrap)
        };
        match pick {
            Some(ix) => self.play_index(ix, cx),
            None => {
                if let Some(old) = self.current
                    && self.tracks.len() > 1
                    && self.tracks.get(old).is_some_and(|t| t.transient)
                {
                    let removed_id = self.tracks[old].id;
                    self.history.retain(|&id| id != removed_id);
                    self.forward.retain(|&id| id != removed_id);
                    self.up_next_queue.retain(|&id| id != removed_id);
                    self.tracks.remove(old);
                    self.current = Some(old.saturating_sub(1).min(self.tracks.len() - 1));
                }
                self.stop(cx);
            }
        }
    }

    fn prev(&mut self, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        if self.active && self.position > Duration::from_secs(3) {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        if self.shuffle {
            while let Some(id) = self.history.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    if let Some(leaving) = self.current.and_then(|c| self.tracks.get(c)) {
                        self.forward.push(leaving.id);
                    }
                    self.play_index_with(ix, false, false, cx);
                    return;
                }
            }
            if self.active {
                self.seek_to(Duration::ZERO, cx);
            } else {
                self.play_index(self.current.unwrap_or(0), cx);
            }
            return;
        }
        if self.active && self.current == Some(0) && self.repeat == Repeat::Off {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        let last = self.tracks.len() - 1;
        let ix = match self.current {
            Some(0) if self.repeat != Repeat::Off => last,
            Some(c) => c.saturating_sub(1).min(last),
            None => 0,
        };
        self.play_index(ix, cx);
    }

    fn seek_relative(&mut self, delta_secs: i32, cx: &mut Context<Self>) {
        if !self.can_seek() {
            return;
        }
        let base = self.live_position();
        let target = shift(base, delta_secs * 1000);
        let clamped = match self.duration {
            Some(d) if d > Duration::from_millis(100) => target.min(d - Duration::from_millis(50)),
            _ => target,
        };
        self.seek_to(clamped, cx);
    }

    fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        self.history.clear();
        self.forward.clear();
        for (i, track) in self.tracks.iter_mut().enumerate() {
            track.played = self.current == Some(i);
        }
        cx.notify();
    }

    fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = self.repeat.cycle();
        cx.notify();
    }

    fn can_seek(&self) -> bool {
        self.active && self.duration.is_some_and(|d| !d.is_zero())
    }

    fn seek_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if let Some(duration) = self.duration {
            let fraction = fraction.clamp(0.0, 1.0);
            let pos = if fraction >= 1.0 && duration > Duration::from_millis(100) {
                duration - Duration::from_millis(50)
            } else {
                duration.mul_f32(fraction)
            };
            self.seek_to(pos, cx);
        }
    }

    fn seek_to(&mut self, pos: Duration, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else { return };
        if !self.active {
            return;
        }
        match engine.seek(pos) {
            Ok(()) => {
                self.position = pos;
                self.status = None;
                self.update_lyric_line();
            }
            Err(err) => self.status = Some(format!("{err:#}").into()),
        }
        cx.notify();
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.set_volume(volume);
            cx.notify();
        }
    }

    fn volume(&self) -> f32 {
        self.engine.as_ref().map(|e| e.volume()).unwrap_or(0.0)
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let volume = self.volume();
        if volume > 0.0 {
            self.volume_before_mute = volume;
            self.set_volume(0.0, cx);
        } else {
            self.set_volume(self.volume_before_mute.max(0.05), cx);
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.active && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }

    // ---------- slider dragging ----------

    pub(crate) fn begin_drag(
        &mut self,
        kind: SliderKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if kind == SliderKind::Seek && !self.can_seek() {
            return;
        }
        self.dragging = Some(kind);
        self.update_drag(position, cx);
    }

    fn update_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.dragging {
            Some(SliderKind::Seek) => {
                self.seek_preview = Some(fraction_in(self.seek_bounds.get(), position));
                cx.notify();
            }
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
            Some(SliderKind::SearchSelect) => {
                let at = self.search_layout.borrow().index_at(f32::from(position.x));
                if let Some(i) = at {
                    self.search_edit.set_cursor(i, true);
                    cx.notify();
                }
            }
            Some(SliderKind::Sidebar) => {
                // The sidebar starts at the window's left edge, so the pointer's
                // x is the new width; store it unscaled.
                let base = (f32::from(position.x) / ui_scale())
                    .clamp(settings::SIDEBAR_MIN, settings::SIDEBAR_MAX)
                    .round();
                if base != self.settings.sidebar_width {
                    self.settings.sidebar_width = base;
                    cx.notify();
                }
            }
            None => {}
        }
    }

    pub(crate) fn scroll_handle_for(&self, target: ScrollTarget) -> ScrollHandle {
        let list = match target {
            ScrollTarget::Library => &self.library_scroll,
            ScrollTarget::Grid => &self.grid_scroll,
            ScrollTarget::Queue => &self.playlist_scroll,
        };
        list.0.borrow().base_handle.clone()
    }

    fn smooth_for(&mut self, target: ScrollTarget) -> &mut SmoothScroll {
        match target {
            ScrollTarget::Library => &mut self.library_smooth,
            ScrollTarget::Grid => &mut self.grid_smooth,
            ScrollTarget::Queue => &mut self.playlist_smooth,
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

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let (Some(SliderKind::Seek), Some(fraction)) = (self.dragging, self.seek_preview.take())
        {
            self.seek_fraction(fraction, cx);
        }
        self.dragging = None;
        cx.notify();
    }

    // ---------- lyrics & bottom bar rendering ----------

    pub(crate) fn render_lyrics(&self, cx: &mut Context<Self>) -> AnyElement {
        let backdrop = self.lyrics_bg.render();
        let wrap = |content: AnyElement| {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(backdrop)
                .child(content)
                .into_any_element()
        };

        let message = |title: &str, hint: &str| {
            div()
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .px_8()
                .text_color(with_alpha(TEXT, 0.85))
                .child(icon_tinted(Icon::Lyrics, 48., with_alpha(TEXT, 0.35)))
                .child(div().h(px(8.)))
                .child(title.to_string())
                .child(
                    div()
                        .text_sm()
                        .text_center()
                        .text_color(with_alpha(TEXT, 0.62))
                        .child(hint.to_string()),
                )
                .into_any_element()
        };

        if self.current.is_none() || (!self.active && self.meta.is_none()) {
            return wrap(message(
                "Nothing playing",
                "Play a track to see its lyrics.",
            ));
        }
        let Some(meta) = &self.meta else {
            return wrap(message("Loading lyrics…", ""));
        };
        let Some(loaded) = &meta.lyrics else {
            return wrap(message(
                "No lyrics found",
                "Put a .lrc or .txt file with the same name next to the track, \
                 or embed lyrics in the file's tags.",
            ));
        };

        let label = match loaded.lyrics {
            Lyrics::Synced(_) => format!("Synced · {}", loaded.source),
            Lyrics::Plain(_) => format!("Unsynced · {}", loaded.source),
        };

        let anim = &self.lyrics_anim;
        // Lines fade out themselves near the top and bottom. A tinted overlay
        // would show as a band against the moving backdrop.
        let fade = LYRIC_EDGE_FADE * ui_scale();

        let list = div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&anim.scroll)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.lyrics_anim.release_scroll();
                this.lyrics_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .px_10();

        let list = match &loaded.lyrics {
            Lyrics::Synced(lines) => {
                let view_h = anim.scroll.bounds().size.height;
                let current = anim.current();
                let sweep = self.current_sweep();
                let lyric_size = (self.settings.lyrics_size.px() * ui_scale()).round();

                list.pt(view_h * anim::ANCHOR)
                    .pb(view_h * (1. - anim::ANCHOR))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        let rest = if current.is_some_and(|c| i < c) {
                            LYRIC_ALPHA_SUNG
                        } else {
                            LYRIC_ALPHA_UPCOMING
                        };
                        let emphasis = anim.emphasis(i);
                        let progress = match current {
                            Some(c) if i < c => 1.,
                            Some(c) if i == c => sweep.unwrap_or(1.),
                            _ => 0.,
                        };
                        let lit = lerp(rest, 1.0, emphasis);
                        let unlit = lerp(rest, LYRIC_ALPHA_UNSUNG, emphasis);
                        let base = if progress >= 1. { lit } else { unlit };
                        let time = line.time;

                        div()
                            .id(("lyric", i))
                            .w_full()
                            .py(px((lyric_size * 0.4).round()))
                            .text_size(px(lyric_size))
                            .line_height(relative(1.3))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(with_alpha(TEXT, base))
                            .opacity(anim.line_opacity(i, fade))
                            .cursor_pointer()
                            .when(emphasis < 0.5, |d| {
                                d.hover(|s| s.text_color(with_alpha(TEXT, LYRIC_ALPHA_HOVER)))
                            })
                            .map(|d| {
                                if line.text.is_empty() {
                                    d.child(icon_tinted(
                                        Icon::Music,
                                        lyric_size,
                                        with_alpha(TEXT, lerp(unlit, lit, progress)),
                                    ))
                                } else if progress > 0. && progress < 1. && lit > unlit {
                                    let text: SharedString = line.text.clone().into();
                                    let (unlit, lit) =
                                        (with_alpha(TEXT, unlit), with_alpha(TEXT, lit));
                                    d.child(
                                        div().relative().w_full().child(text.clone()).child(
                                            canvas(
                                                |_, _, _| {},
                                                move |bounds, _, window, cx| {
                                                    sweep::paint_lit(
                                                        &text, progress, unlit, lit, bounds,
                                                        window, cx,
                                                    )
                                                },
                                            )
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_full(),
                                        ),
                                    )
                                } else {
                                    d.child(line.text.clone())
                                }
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.seek_to_lyric(time, cx)),
                            )
                    }))
            }
            Lyrics::Plain(lines) => {
                let plain_size = (self.settings.lyrics_size.plain_px() * ui_scale()).round();
                list.py(px(fade))
                    .children(lines.iter().enumerate().map(move |(i, line)| {
                        div()
                            .id(("lyric", i))
                            .w_full()
                            .text_size(px(plain_size))
                            .line_height(relative(1.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(with_alpha(TEXT, 0.85))
                            .opacity(anim.line_opacity(i, fade))
                            .child(if line.is_empty() {
                                " ".to_string()
                            } else {
                                line.clone()
                            })
                    }))
            }
        };

        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .px_4()
                    .pt_2()
                    .text_xs()
                    .text_color(with_alpha(TEXT, 0.55))
                    .child(label)
                    .children(self.render_lyrics_sync_button(cx)),
            )
            .child(div().flex_1().min_h_0().child(list))
            .children(self.render_lyrics_sync_panel(cx))
            .into_any_element();

        wrap(content)
    }

    fn render_album_art(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current_track = self.current.and_then(|ix| self.tracks.get(ix));
        let jump_album = current_track
            .and_then(|t| self.library_by_path.get(&t.path))
            .map(|&ix| &self.library_tracks[ix])
            .filter(|lt| lt.album.is_some())
            .map(library::album_key_for);
        let art = self
            .meta
            .as_ref()
            .and_then(|m| m.art.clone())
            .or_else(|| current_track.and_then(|t| t.thumb.clone()));

        let art_px = (ART_SIZE * ui_scale()).round();
        let frame = div()
            .id("now-playing-art")
            .flex_none()
            .size(px(art_px))
            .rounded_lg()
            .overflow_hidden()
            .when_some(jump_album, |d, ak| {
                d.cursor_pointer()
                    .tooltip(|_, cx| cx.new(|_| views::TextTooltip("Go to album".into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                    }))
            });

        match art {
            Some(cover) => frame.child(
                decoded_images::art(cover)
                    .size_full()
                    .rounded_lg()
                    .object_fit(ObjectFit::Cover),
            ),
            None => frame
                .bg(rgb(TRACK_BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Music, 26., MUTED)),
        }
    }

    /// Single-deck modern bottom player bar:
    /// Left: Cover art + Title + separately clickable Artist & Album + Heart
    /// Center: Transport controls stacked cleanly over the Seek slider
    /// Right: Info / Lyrics / Queue toggles + Mute & scroll-wheel Volume slider
    fn render_player_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title: SharedString = track
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing playing".into());
        let is_fav = track.is_some_and(|t| self.library_store.favorites.contains(&t.path));

        let lib_entry = track
            .and_then(|t| self.library_by_path.get(&t.path))
            .map(|&ix| &self.library_tracks[ix]);
        let artist_text = track.and_then(|t| t.artist.clone());
        let album_text = track.and_then(|t| t.album.clone());
        let jump_artist = lib_entry
            .filter(|lt| lt.artist.is_some())
            .map(library::artist_key_for);
        let jump_album = lib_entry
            .filter(|lt| lt.album.is_some())
            .map(library::album_key_for);

        let fraction = match (self.seek_preview, self.duration) {
            (Some(preview), _) => preview,
            (None, Some(d)) if !d.is_zero() => {
                (self.position.as_secs_f32() / d.as_secs_f32()).min(1.0)
            }
            _ => 0.0,
        };
        let shown_position = match (self.seek_preview, self.duration) {
            (Some(preview), Some(d)) => d.mul_f32(preview),
            _ => self.position,
        };
        let left_time = match (self.seek_hover, self.duration, self.dragging) {
            (Some(hover_f), Some(d), None) if self.can_seek() => format_time(d.mul_f32(hover_f)),
            _ => format_time(shown_position),
        };
        let hovering_seek = self.seek_hover.is_some() && self.dragging.is_none() && self.can_seek();
        let right_time = match self.duration {
            Some(d) if self.settings.show_remaining_time => {
                format!("-{}", format_time(d.saturating_sub(shown_position)))
            }
            Some(d) => format_time(d),
            None => "--:--".into(),
        };

        let seek_bar = slider(
            "seek",
            fraction,
            5.,
            self.can_seek(),
            self.dragging == Some(SliderKind::Seek) || self.seek_hover.is_some(),
            self.seek_bounds.clone(),
        )
        .flex_1()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Seek, ev.position, cx)
            }),
        );

        // ---- Left: Now Playing ----
        let subtitle_row = div()
            .flex()
            .items_center()
            .gap_1p5()
            .min_w_0()
            .text_xs()
            .text_color(rgb(MUTED))
            .when_some(artist_text.clone(), |d, artist| {
                d.child(
                    div()
                        .id("np-artist")
                        .truncate()
                        .when_some(jump_artist, |el, ark| {
                            el.cursor_pointer()
                                .hover(|s| s.text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                                }))
                        })
                        .child(artist),
                )
            })
            .when(artist_text.is_some() && album_text.is_some(), |d| {
                d.child(div().flex_none().text_color(rgb(DIM)).child("·"))
            })
            .when_some(album_text, |d, album| {
                d.child(
                    div()
                        .id("np-album")
                        .truncate()
                        .when_some(jump_album, |el, ak| {
                            el.cursor_pointer()
                                .hover(|s| s.text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                }))
                        })
                        .child(album),
                )
            });

        let left_cluster = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .child(self.render_album_art(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(title),
                            )
                            .when(track.is_some(), |d| {
                                d.child(
                                    div()
                                        .id("now-playing-fav")
                                        .size(px(28.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(BUTTON)))
                                        .tooltip(|_, cx| {
                                            cx.new(|_| views::TextTooltip("Favorite (F)".into()))
                                                .into()
                                        })
                                        .child(icon(
                                            if is_fav {
                                                Icon::HeartFilled
                                            } else {
                                                Icon::Heart
                                            },
                                            16.,
                                            if is_fav { p.accent } else { MUTED },
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_favorite_current(cx)
                                        })),
                                )
                            }),
                    )
                    .child(subtitle_row),
            );

        // ---- Center: Transport + Seek ----
        let play_icon = if self.is_playing() {
            Icon::Pause
        } else {
            Icon::Play
        };
        let center_cluster = div()
            .flex_1()
            .max_w(px(600.))
            .min_w(px(280.))
            .px_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        mode_button("shuffle", Icon::Shuffle, self.shuffle)
                            .tooltip(|_, cx| {
                                cx.new(|_| views::TextTooltip("Shuffle (S)".into())).into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_shuffle(cx))),
                    )
                    .child(
                        round_button("prev", Icon::Prev, 38., 18., PANEL, BUTTON, TEXT)
                            .tooltip(|_, cx| {
                                cx.new(|_| views::TextTooltip("Previous (←)".into())).into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
                    )
                    .child(
                        round_button("play", play_icon, 46., 21., p.accent, p.hover, 0xffffff)
                            .tooltip(|_, cx| {
                                cx.new(|_| views::TextTooltip("Play / Pause (Space)".into()))
                                    .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        round_button("next", Icon::Next, 38., 18., PANEL, BUTTON, TEXT)
                            .tooltip(|_, cx| {
                                cx.new(|_| views::TextTooltip("Next (→)".into())).into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode_button(
                            "repeat",
                            if self.repeat == Repeat::One {
                                Icon::RepeatOne
                            } else {
                                Icon::Repeat
                            },
                            self.repeat != Repeat::Off,
                        )
                        .tooltip(|_, cx| cx.new(|_| views::TextTooltip("Repeat (R)".into())).into())
                        .on_click(cx.listener(|this, _, _, cx| this.cycle_repeat(cx))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .w(px(46.))
                            .flex_none()
                            .text_right()
                            .text_xs()
                            .text_color(rgb(if hovering_seek { p.accent } else { MUTED }))
                            .child(left_time),
                    )
                    .child(seek_bar)
                    .child(
                        div()
                            .id("toggle-remaining-time")
                            .w(px(46.))
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .child(right_time)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.show_remaining_time =
                                    !this.settings.show_remaining_time;
                                cx.notify();
                            })),
                    ),
            );

        // ---- Right: View Toggles & Volume ----
        let volume = self.volume();
        let volume_icon = if volume <= 0.0 {
            Icon::VolumeMute
        } else if volume < 0.5 {
            Icon::VolumeLow
        } else {
            Icon::VolumeHigh
        };
        let volume_bar = slider(
            "volume",
            volume,
            5.,
            self.engine.is_some(),
            self.dragging == Some(SliderKind::Volume),
            self.volume_bounds.clone(),
        )
        .w(px(110.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Volume, ev.position, cx)
            }),
        );

        let util_btn = |id: &'static str,
                        glyph: Icon,
                        tip: &'static str,
                        on: bool,
                        dot: bool,
                        enabled: bool| {
            let fg = if on {
                p.accent
            } else if enabled {
                MUTED
            } else {
                DIM
            };
            div()
                .id(id)
                .relative()
                .size(px(36.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .when(on, |d| d.bg(rgb(p.row_active)))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(rgb(if on { p.soft_hover } else { BUTTON })))
                })
                .tooltip(move |_, cx| cx.new(|_| views::TextTooltip(tip.into())).into())
                .child(icon(glyph, 18., fg))
                .when(dot && !on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .right(px(5.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    )
                })
        };

        let queue_tip: &'static str = "Playback Queue (Q)";
        let right_cluster = div()
            .id("volume-wheel-zone")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap_1p5()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
                if dy.abs() > 0.1 {
                    let step = if dy > 0. { 0.05 } else { -0.05 };
                    this.set_volume(this.volume() + step, cx);
                }
            }))
            .child(
                util_btn(
                    "now-playing-info",
                    Icon::Info,
                    "Track Info (I)",
                    self.info_modal.is_some(),
                    false,
                    track.is_some(),
                )
                .when(track.is_some(), |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.toggle_track_info_current(cx)))
                }),
            )
            .child(
                util_btn(
                    "lyrics-toggle",
                    Icon::Lyrics,
                    "Lyrics (L)",
                    self.nav == NavView::Lyrics,
                    self.lyrics().is_some(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_lyrics(cx))),
            )
            .child(
                util_btn(
                    "queue-toggle",
                    Icon::Queue,
                    queue_tip,
                    self.nav == NavView::Queue,
                    !self.up_next_queue.is_empty(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_queue(cx))),
            )
            .child(div().w(px(1.)).h(px(20.)).mx_1().bg(rgb(TRACK_BG)))
            .child(
                round_button("mute", volume_icon, 34., 18., PANEL, BUTTON, MUTED)
                    .tooltip(move |_, cx| {
                        let pct = (volume * 100.).round() as u32;
                        cx.new(|_| views::TextTooltip(format!("Volume {pct}% · Mute (M)").into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
            )
            .child(volume_bar)
            .child(
                div()
                    // Wide enough for "100%" at any window size.
                    .w(px(scaled(46.)))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_right()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("{}%", (volume * 100.).round() as u32)),
            );

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2p5()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(left_cluster)
            .child(center_cluster)
            .child(right_cluster)
    }
}

impl Render for MusicPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.decoded_images.collect(cx);
        // A text field opened without a window at hand (e.g. a new
        // playlist's name) still needs the keyboard.
        if self.active_input.is_some() && !self.focus_handle.is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        let scale = ui_scale_for_width(f32::from(window.viewport_size().width));
        if (scale - ui_scale()).abs() > 0.005 {
            UI_SCALE_BITS.store(scale.to_bits(), AtomicOrdering::Relaxed);
            window.set_rem_size(px(BASE_REM * scale));
        }
        let wb = match window.window_bounds() {
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => {
                settings::SavedWindowBounds {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    width: f32::from(b.size.width),
                    height: f32::from(b.size.height),
                    maximized: true,
                }
            }
            WindowBounds::Windowed(b) => settings::SavedWindowBounds {
                x: f32::from(b.origin.x),
                y: f32::from(b.origin.y),
                width: f32::from(b.size.width),
                height: f32::from(b.size.height),
                maximized: false,
            },
        };
        if wb.width >= 640. && wb.height >= 460. {
            self.settings.window_bounds = Some(wb);
        }
        self.ensure_view_cache();
        self.step_lyrics(window);
        self.step_smooth_scroll(window);
        self.sync_window_title(window);
        // Only drive per-frame redraws for the 3-bar playing indicator on views
        // that actually display track rows (skip Albums/Artists grids & Lyrics).
        let shows_playing_bars = !matches!(
            self.nav,
            NavView::Lyrics | NavView::Albums | NavView::Artists
        );
        if shows_playing_bars && self.is_playing() {
            window.request_animation_frame();
        }
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        if self.external_drag_over && !cx.has_active_drag() {
            self.external_drag_over = false;
        }
        self.step_autoscroll(window);

        let shortcuts_free =
            !self.show_settings && !self.dialog_open() && self.active_input.is_none();

        div()
            .track_focus(&self.focus_handle)
            // While a text field has the keyboard, switch context so the
            // single-key shortcuts (space, S, F, arrows...) don't fire and
            // the keys reach the field instead.
            .key_context(if self.active_input.is_some() {
                "MusicPlayerTyping"
            } else {
                "MusicPlayer"
            })
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(move |this, _: &PlayPause, _, cx| {
                if shortcuts_free {
                    this.toggle_play(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &NextTrack, _, cx| {
                if shortcuts_free {
                    this.next(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &PrevTrack, _, cx| {
                if shortcuts_free {
                    this.prev(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &SeekForward, _, cx| {
                if shortcuts_free {
                    this.seek_relative(5, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &SeekBackward, _, cx| {
                if shortcuts_free {
                    this.seek_relative(-5, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleLyrics, _, cx| {
                if shortcuts_free {
                    this.toggle_lyrics(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleQueue, _, cx| {
                if shortcuts_free {
                    this.toggle_queue(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleMute, _, cx| {
                if shortcuts_free {
                    this.toggle_mute(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleFavorite, _, cx| {
                if shortcuts_free {
                    this.toggle_favorite_current(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleTrackInfo, _, cx| {
                if !this.show_settings && this.tag_editor.is_none() && this.active_input.is_none() {
                    this.toggle_track_info_current(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.focus_search(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseMenu, _, cx| {
                if let Some(ActiveInput::PlaylistName(ix)) = this.active_input {
                    this.finish_playlist_rename(ix);
                }
                this.active_input = None;
                if this.tag_editor.is_some() {
                    this.request_close_tag_editor(cx);
                    return;
                }
                if this.color_picker.is_some() {
                    this.close_color_picker(cx);
                    return;
                }
                this.picking_playlist_icon = None;
                this.lyrics_sync_open = false;
                this.close_context_menu(cx);
                this.close_track_info(cx);
                this.close_settings(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if this.tag_editor.is_none() {
                    this.toggle_settings(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleShuffle, _, cx| {
                if shortcuts_free {
                    this.toggle_shuffle(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &CycleRepeat, _, cx| {
                if shortcuts_free {
                    this.cycle_repeat(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &VolumeUp, _, cx| {
                if shortcuts_free {
                    let v = this.volume();
                    this.set_volume(v + 0.05, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &VolumeDown, _, cx| {
                if shortcuts_free {
                    let v = this.volume();
                    this.set_volume(v - 0.05, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NavBack, _, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.go_back(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NavForward, _, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.go_forward(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.flush_persistence();
                cx.quit();
            }))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| {
                    if !this.show_settings && !this.dialog_open() {
                        this.go_back(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| {
                    if !this.show_settings && !this.dialog_open() {
                        this.go_forward(cx);
                    }
                }),
            )
            // Unfocus active text inputs when clicking outside them.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(ActiveInput::PlaylistName(ix)) = this.active_input {
                        this.finish_playlist_rename(ix);
                        cx.notify();
                    } else if this.active_input.is_some() {
                        this.active_input = None;
                        cx.notify();
                    }
                }),
            )
            // Dragging external files/folders from Windows Explorer
            .on_drag_move(
                cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                    if !this.external_drag_over {
                        this.external_drag_over = true;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                this.external_drag_over = false;
                if this.tag_editor.is_some() {
                    if let Some(image) = dropped.paths().first() {
                        this.use_cover_file(image.clone(), cx);
                    }
                } else {
                    this.ingest_user_paths(dropped.paths().to_vec(), cx);
                }
            }))
            // Slider drag + seek hover tracking
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.dragging.is_some() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.update_drag(ev.position, cx);
                    } else {
                        this.end_drag(cx);
                    }
                } else {
                    let sb = this.seek_bounds.get();
                    let new_hover = if this.can_seek() && sb.contains(&ev.position) {
                        Some(fraction_in(sb, ev.position))
                    } else {
                        None
                    };
                    if new_hover != this.seek_hover {
                        this.seek_hover = new_hover;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx)
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx)
                    }
                }),
            )
            // Keep the resize cursor while the sidebar edge is being dragged,
            // even when the pointer runs ahead of the thin handle.
            .when(self.dragging == Some(SliderKind::Sidebar), |d| {
                d.cursor_col_resize()
            })
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(self.render_topbar(cx))
                            .child(self.render_main_view(window, cx)),
                    ),
            )
            .when_some(self.status.clone(), |d, status| {
                d.child(
                    div()
                        .px_4()
                        .py_1()
                        .bg(rgb(PANEL))
                        .text_xs()
                        .text_color(rgb(ERROR))
                        .child(status),
                )
            })
            .child(self.render_player_bar(cx))
            .when(self.external_drag_over && self.tag_editor.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_2()
                        .rounded_xl()
                        .border_2()
                        .border_color(Hsla::from(rgb(palette().accent)))
                        .bg(with_alpha(palette().accent, 0.10))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded_lg()
                                .bg(rgb(PANEL))
                                .shadow_lg()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(palette().accent))
                                .child("Drop files or folders to add to your Library"),
                        ),
                )
            })
            .children(self.render_context_menu(cx))
            .children(self.render_track_info(cx))
            .children(self.render_tag_editor(cx))
            .children(self.render_settings(cx))
    }
}

fn slider(
    id: &'static str,
    fraction: f32,
    track_height: f32,
    enabled: bool,
    active: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    const HIT_HEIGHT: f32 = 22.;
    let thumb = if active { 17. } else { 15. };
    let fraction = fraction.clamp(0.0, 1.0);

    div()
        .id(id)
        .relative()
        .h(px(HIT_HEIGHT))
        .flex()
        .items_center()
        .when(enabled, |d| d.cursor_pointer())
        .child(
            div()
                .w_full()
                .h(px(track_height))
                .rounded_full()
                .bg(rgb(TRACK_BG))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(rgb(if enabled { palette().accent } else { TRACK_BG })),
                ),
        )
        .when(enabled, |d| {
            d.child(
                div()
                    .absolute()
                    .left(relative(fraction))
                    .top(px((HIT_HEIGHT - thumb) / 2.))
                    .ml(px(-thumb / 2.))
                    .size(px(thumb))
                    .rounded_full()
                    .bg(rgb(THUMB)),
            )
        })
        .child(
            canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
}

fn fraction_in(bounds: Bounds<Pixels>, point: Point<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0.;
    }
    (f32::from(point.x - bounds.origin.x) / width).clamp(0.0, 1.0)
}

fn fraction_y_in(bounds: Bounds<Pixels>, point: Point<Pixels>) -> f32 {
    let height = f32::from(bounds.size.height);
    if height <= 0. {
        return 0.;
    }
    (f32::from(point.y - bounds.origin.y) / height).clamp(0.0, 1.0)
}

fn round_button(
    id: &'static str,
    glyph: Icon,
    diameter: f32,
    icon_size: f32,
    bg: u32,
    hover: u32,
    fg: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(diameter))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .cursor_pointer()
        .child(icon(glyph, icon_size, fg))
}

fn mode_button(id: &'static str, glyph: Icon, on: bool) -> Stateful<Div> {
    round_button(
        id,
        glyph,
        42.,
        21.,
        PANEL,
        BUTTON,
        if on { palette().accent } else { MUTED },
    )
    .relative()
    .when(on, |d| {
        d.child(
            div()
                .absolute()
                .bottom(px(1.))
                .left(px(19.))
                .size(px(4.))
                .rounded_full()
                .bg(rgb(palette().accent)),
        )
    })
}

pub(crate) fn format_time(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

pub(crate) fn format_duration_long(d: Duration) -> String {
    let mins = (d.as_secs() + 30) / 60;
    if mins >= 60 {
        let h = mins / 60;
        let m = mins % 60;
        if m == 0 {
            format!("{h} hr")
        } else {
            format!("{h} hr {m} min")
        }
    } else {
        format!("{} min", mins.max(1))
    }
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12))
}

fn this_queue_matches<'a>(
    tracks: &'a mut [Track],
    path: &'a Path,
) -> impl Iterator<Item = &'a mut Track> {
    tracks.iter_mut().filter(move |t| t.path == path)
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn collect_audio_paths(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if path.is_file() {
        if is_audio_file(path) {
            out.push(path.to_path_buf());
        }
        return;
    }
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    children.sort_by(|a, b| {
        let a_name = a
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let b_name = b
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        natural_cmp(&a_name, &b_name)
    });
    for child in children {
        collect_audio_paths(&child, out, depth + 1);
    }
}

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
            KeyBinding::new("ctrl-f", FocusSearch, Some("MusicPlayer")),
            KeyBinding::new("/", FocusSearch, Some("MusicPlayer")),
            KeyBinding::new("escape", CloseMenu, Some("MusicPlayer")),
            KeyBinding::new("s", ToggleShuffle, Some("MusicPlayer")),
            KeyBinding::new("r", CycleRepeat, Some("MusicPlayer")),
            KeyBinding::new("alt-left", NavBack, None),
            KeyBinding::new("alt-right", NavForward, None),
            KeyBinding::new("ctrl-,", OpenSettings, Some("MusicPlayer")),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);

        let initial_window_bounds = match Settings::load().window_bounds {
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
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let entity = cx.new(|cx| MusicPlayer::new(window, cx));
                let _ = window_player.set(entity.downgrade());
                entity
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

#[cfg(test)]
mod tests {
    use super::{
        AUTOSCROLL_MAX_SPEED, AUTOSCROLL_ZONE, autoscroll_velocity, format_time, gap_at,
        natural_cmp, scroll_for_thumb, scrollbar_layout, shifted_index, ui_scale_for_width,
    };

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
    use crate::views::eq_bar_level;
    use std::time::Duration;

    #[test]
    fn ui_scale_follows_width_gently_and_is_clamped() {
        assert!((ui_scale_for_width(1320.) - 1.0).abs() < 1e-6);
        // 20% wider window -> 10% bigger UI.
        assert!((ui_scale_for_width(1584.) - 1.1).abs() < 1e-4);
        // Huge and tiny windows hit the clamps.
        assert_eq!(ui_scale_for_width(3840.), 1.15);
        assert_eq!(ui_scale_for_width(600.), 0.92);
        // Monotonic in between.
        assert!(ui_scale_for_width(1200.) < ui_scale_for_width(1400.));
    }

    #[test]
    fn natural_sort_orders_track_numbers_and_case() {
        let mut names = vec![
            "10 - Ten.mp3",
            "2 - Two.mp3",
            "1 - One.mp3",
            "zebra.mp3",
            "Alpha.mp3",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "1 - One.mp3",
                "2 - Two.mp3",
                "10 - Ten.mp3",
                "Alpha.mp3",
                "zebra.mp3"
            ]
        );
    }

    #[test]
    fn eq_bars_stay_in_range_and_animate() {
        for i in 0..6 {
            let a = eq_bar_level(0.1, i);
            let b = eq_bar_level(0.35, i);
            assert!((0.0..=1.0).contains(&a), "bar {i} out of range: {a}");
            assert!((0.0..=1.0).contains(&b), "bar {i} out of range: {b}");
            assert!((a - b).abs() > 1e-3, "bar {i} did not move");
        }
    }

    #[test]
    fn format_time_supports_hours() {
        assert_eq!(format_time(Duration::from_secs(65)), "1:05");
        assert_eq!(format_time(Duration::from_secs(3665)), "1:01:05");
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

    #[test]
    fn shifted_index_tracks_items() {
        for len in 1..7 {
            for from in 0..len {
                for to in 0..len {
                    let mut v: Vec<usize> = (0..len).collect();
                    let item = v.remove(from);
                    v.insert(to, item);
                    for ix in 0..len {
                        assert_eq!(
                            v[shifted_index(ix, from, to)],
                            ix,
                            "len {len}, move {from}->{to}, index {ix}"
                        );
                    }
                }
            }
        }
    }
}
