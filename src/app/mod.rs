//! The player itself: [`MusicPlayer`] holds all of the app's state, and each
//! module here adds the actions for one part of it. Drawing lives in
//! [`crate::ui`].

#[cfg(test)]
mod big_library;
mod input;
mod library_ops;
mod loudness;
pub(crate) mod lyrics;
mod navigation;
pub(crate) mod notices;
mod persistence;
#[cfg(target_os = "android")]
mod phone;
#[cfg(target_os = "android")]
mod phone_keyboard;
mod play_log;
mod play_order;
mod playlist_covers;
mod playlist_files;
mod playlists;
mod queue;
pub mod scan;
pub mod scrolling;
pub mod selection;
mod session;
pub mod state;
pub(crate) mod tints;
mod transport;
mod view_cache;
mod watcher;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, FocusHandle, Pixels, Point, ScrollHandle, UniformListScrollHandle, Window, px,
};

use crate::{
    app::{
        notices::Notices,
        persistence::Saved,
        selection::Selection,
        state::{
            ActiveInput, ContextMenu, InfoModalState, NavView, PlaylistDrag, QueueSource,
            SliderKind, Track, ViewCache,
        },
    },
    audio::{
        engine::AudioEngine,
        media_keys::MediaKeys,
        playback::{Repeat, Rng},
        spectrum::Spectrum,
    },
    files::collect_audio_paths,
    library::{self, CustomCover, LibraryStore, LibraryTrack},
    lyrics::{anim::LyricsAnim, backdrop::LyricsBgState, pace::FramePacer},
    settings::{self, Settings, palette},
    storage::{Health, LIBRARY, POSITION, QUEUE, SETTINGS},
    tags::metadata::TrackMeta,
    theme::BASE_REM,
    ui::{
        color_picker::ColorPickerState,
        cover_swipe::{Beside, CoverSwipe},
        cover_viewer::CoverViewer,
        crop_editor::CropEditor,
        decoded_images::{self, DecodedImages, header_size},
        player_slide::{CoverPlaces, Pull, Slide},
        smooth_scroll::SmoothScroll,
        tag_editor, text_edit,
    },
};

pub(crate) struct MusicPlayer {
    pub(crate) engine: Option<AudioEngine>,
    /// Active playback queue.
    pub(crate) tracks: Vec<Track>,
    pub(crate) next_track_id: u64,
    pub(crate) queue_scan_gen: u64,
    pub(crate) library_scan_gen: u64,
    pub(crate) current: Option<usize>,
    pub(crate) duration: Option<Duration>,
    pub(crate) position: Duration,
    pub(crate) active: bool,
    pub(crate) meta: Option<TrackMeta>,
    /// Id of the song whose [`Self::meta`] is being read.
    pub(crate) meta_loading: Option<u64>,
    pub(crate) notices: Notices,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) volume_before_mute: f32,

    // ---- navigation, library & search ----
    pub(crate) nav: NavView,
    pub(crate) last_non_lyrics_view: NavView,
    pub(crate) nav_back_stack: Vec<NavView>,
    pub(crate) nav_forward_stack: Vec<NavView>,
    pub(crate) library_store: LibraryStore,
    /// Something the user did isn't saved yet.
    pub(crate) library_dirty: bool,
    /// When background work first found something that isn't saved yet.
    pub(crate) library_found_since: Option<Instant>,
    /// Songs are being measured in the background.
    pub(crate) measuring_loudness: bool,
    /// Songs measured since the app opened, whether or not it worked.
    pub(crate) loudness_tried: HashSet<PathBuf>,
    /// Songs still to be measured, the next one last.
    pub(crate) loudness_backlog: Vec<PathBuf>,
    /// Songs to measure again, though that was done before.
    pub(crate) loudness_stale: HashSet<PathBuf>,
    pub(crate) saving_library: bool,
    pub(crate) library_tracks: Vec<LibraryTrack>,
    pub(crate) library_by_path: HashMap<PathBuf, usize>,
    pub(crate) view_cache: ViewCache,
    pub(crate) scanning_library: usize,
    pub(crate) search_query: String,
    pub(crate) search_edit: text_edit::TextEdit,
    pub(crate) search_layout: std::rc::Rc<std::cell::RefCell<text_edit::FieldLayout>>,
    pub(crate) active_input: Option<ActiveInput>,
    pub(crate) external_drag_over: bool,
    /// Saved timestamp from the previous session, applied the first time the
    /// restored track is played.
    pub(crate) restored_resume_pos: Option<Duration>,

    // ---- slider dragging & hover ----
    pub(crate) dragging: Option<SliderKind>,
    pub(crate) seek_preview: Option<f32>,
    pub(crate) seek_hover: Option<f32>,
    pub(crate) seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Without the line along its top.
    pub(crate) player_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// What the seek bar showed last: see [`MusicPlayer::shown_progress`].
    pub(crate) shown_progress: (u64, u64, u32),
    /// Clicks on the wolf so far, and when the last one was.
    pub(crate) wolf_pokes: (u8, Option<Instant>),
    pub(crate) volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_sv_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_hue_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) color_picker: Option<ColorPickerState>,

    // ---- lyrics & scrolling ----
    pub(crate) lyrics_anim: LyricsAnim,
    pub(crate) window_title: String,
    /// Media keys and the system's now-playing display.
    pub(crate) media_keys: Option<MediaKeys>,
    pub(crate) anim_origin: Instant,
    pub(crate) context_menu: Option<ContextMenu>,
    /// How it's shown on a phone.
    pub(crate) menu_sheet: Option<crate::ui::menu_sheet::MenuSheet>,
    pub(crate) drag: Option<PlaylistDrag>,
    pub(crate) song_touch: crate::ui::song_touch::SongTouch,
    /// The songs picked in the open list with Ctrl- and Shift-click.
    pub(crate) selection: Selection,
    pub(crate) playlist_scroll: UniformListScrollHandle,
    pub(crate) library_scroll: UniformListScrollHandle,
    /// Where the first song is in it, on a page that scrolls as a whole.
    pub(crate) songs_from: Rc<Cell<Pixels>>,
    pub(crate) grid_scroll: UniformListScrollHandle,
    pub(crate) playlist_smooth: SmoothScroll,
    pub(crate) picker_scroll: UniformListScrollHandle,
    pub(crate) picker_smooth: SmoothScroll,
    pub(crate) library_smooth: SmoothScroll,
    pub(crate) grid_smooth: SmoothScroll,
    pub(crate) lyrics_smooth: SmoothScroll,
    pub(crate) settings_smooth: SmoothScroll,
    pub(crate) stats_smooth: SmoothScroll,
    pub(crate) info_smooth: SmoothScroll,
    /// The list of third-party licenses, opened from Settings.
    pub(crate) show_credits: bool,
    pub(crate) credits_smooth: SmoothScroll,
    /// The row of albums on an artist's page.
    pub(crate) artist_albums_smooth: SmoothScroll,
    pub(crate) sidebar_smooth: SmoothScroll,
    /// The dialogs' way in and out.
    pub(crate) dialogs: crate::ui::dialogs::Dialogs,
    pub(crate) info_modal: Option<InfoModalState>,
    pub(crate) tag_editor: Option<tag_editor::TagEditor>,
    pub(crate) tag_editor_id: u64,
    pub(crate) editor_smooth: SmoothScroll,
    /// The top of a playlist's page, while its cover is being picked.
    pub(crate) cover_smooth: SmoothScroll,
    /// The playing file is closed for a moment while a save replaces it.
    pub(crate) swapping_files: usize,
    /// The per-song lyrics timing panel is open on the Lyrics page.
    pub(crate) lyrics_sync_open: bool,
    pub(crate) lyrics_editor: Option<crate::ui::lyrics_editor::LyricsEditor>,
    /// The id of the last song looked up online, and how that went.
    pub(crate) lyrics_lookup: Option<(u64, lyrics::Lookup)>,
    pub(crate) lyrics_matches: Option<crate::ui::lyrics_matches::LyricsMatches>,
    pub(crate) song_picker: Option<crate::ui::song_picker::SongPicker>,
    pub(crate) playlist_deletion: Option<crate::ui::playlist_deletion::PlaylistDeletion>,
    /// The playing song's next lyrics, while the ones on screen fade out.
    pub(crate) lyrics_swap: Option<crate::lyrics::swap::Swap>,
    /// While lyrics come in, after that or as their page is opened.
    pub(crate) lyrics_entered: Option<crate::lyrics::swap::Entrance>,
    /// The page that was just left, while it makes way for the next.
    pub(crate) page_change: Option<crate::ui::page_change::PageChange>,
    pub(crate) picking_playlist_icon: Option<usize>,
    /// Images chosen for playlists and artists, loaded and cropped.
    pub(crate) custom_covers: HashMap<CustomCover, Arc<gpui::Image>>,
    pub(crate) crop_editor: Option<CropEditor>,
    pub(crate) cover_viewer: Option<CoverViewer>,
    /// Where on the scrollbar thumb the pointer grabbed it (px from its top).
    pub(crate) scrollbar_grab: f32,
    /// Size of the window's usable safe content area, as of the last frame.
    pub(crate) window_width: f32,
    pub(crate) window_height: f32,
    /// Display pixel density (physical pixels per logical pixel).
    pub(crate) scale_factor: f32,
    /// System UI and keyboard insets (status bar, display cutouts, Android navbar, IME).
    pub(crate) window_insets: gpui::Edges<Pixels>,
    /// Which of the phone's files the user lets the player use.
    #[cfg(target_os = "android")]
    pub(crate) file_access: crate::android::files::Access,
    #[cfg(target_os = "android")]
    pub(crate) keyboard: phone_keyboard::PhoneKeyboard,
    pub(crate) table_slide: TableSlide,
    pub(crate) tints: tints::Tints,
    /// When the playing song's cover began to move to the sidebar or back.
    pub(crate) cover_slide: Option<Instant>,
    /// The playlist name being typed while `active_input` is `PlaylistName`.
    /// The playlist keeps its old name until the edit is committed.
    pub(crate) rename_edit: Option<text_edit::TextEdit>,
    /// What the name field measured when last drawn, for mouse clicks.
    pub(crate) rename_layout: std::rc::Rc<std::cell::RefCell<text_edit::FieldLayout>>,
    /// Where that field is on a phone's Library page.
    pub(crate) rename_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Which decoded covers to keep; the rest are freed.
    pub(crate) decoded_images: DecodedImages,
    /// The moving background of the Lyrics view.
    pub(crate) lyrics_bg: LyricsBgState,
    /// What draws [`Self::lyrics_bg`], under the rest of the window.
    pub(crate) backdrop_layer: Option<gpui::WeakEntity<crate::ui::layers::BackdropLayer>>,
    pub(crate) spectrum: Spectrum,
    pub(crate) liquid_pacer: FramePacer,
    /// For the lyrics' wipe and a title that scrolls.
    pub(crate) wipe_pacer: FramePacer,
    pub(crate) lyrics_frame: lyrics::LyricsFrame,
    pub(crate) awaiting_lyrics_frame: bool,
    pub(crate) full_view: FullView,
    /// Where the pointer is, and when it last moved. The buttons over the lyrics
    /// show for a while after that.
    pub(crate) pointer: Option<(Point<Pixels>, Instant)>,
    pub(crate) shown_song: Option<ShownSong>,
    /// When the wait for the playing song's lyrics and cover began, if they
    /// aren't ready.
    pub(crate) song_wait: Option<Instant>,

    // ---- play order ----
    pub(crate) queue_source: QueueSource,
    pub(crate) shuffle: bool,
    pub(crate) repeat: Repeat,
    /// What each move to another song took off the top of the queue, latest
    /// last, so that Previous can put it back.
    pub(crate) history: std::collections::VecDeque<Vec<Track>>,
    pub(crate) rng: Rng,
    /// The song a used-up queue starts over with, once it was shown.
    pub(crate) starts_over: Option<queue::StartsOver>,

    /// What's kept for the history.
    pub(crate) play_log: play_log::PlayLog,

    // ---- settings ----
    pub(crate) settings: Settings,
    pub(crate) saved_settings: Saved<Settings>,
    pub(crate) saved_queue: Saved<session::SavedQueue>,
    /// Incremented whenever the queue tracks or source change, so periodic
    /// persistence can skip O(N) queue comparisons in O(1).
    pub(crate) queue_rev: u64,
    /// `(queue_rev, restore_playlist)` at the last time `saved_queue` matched.
    pub(crate) saved_queue_rev: Option<(u64, bool)>,
    pub(crate) saved_position: Saved<session::SavedPosition>,
    pub(crate) cli_session: bool,
    pub(crate) show_settings: bool,
    pub(crate) save_countdown: u8,
    /// Where the playing song's moving bars go, filled in as the song list is
    /// drawn. See [`crate::ui::playing_bars`].
    pub(crate) playing_bars: crate::ui::playing_bars::SharedSpot,
    /// The lyric being sung, filled in as the lyrics are drawn, and what draws it.
    pub(crate) wiped_line: crate::ui::lyrics_wipe::SharedLine,
    pub(crate) wipe_layer: Option<gpui::WeakEntity<crate::ui::lyrics_wipe::WipeLayer>>,
    /// The part of a long title that scrolls in the full-screen view.
    pub(crate) title_scroll: crate::ui::scrolling_title::SharedTitle,
    /// The same for the artist, on a phone.
    pub(crate) artist_scroll: crate::ui::scrolling_title::SharedTitle,
    /// Track id currently being opened off-thread for gapless pre-queueing.
    pub(crate) gapless_preparing: Option<u64>,
    /// Available audio output device names, refreshed when opening Settings.
    pub(crate) output_devices: Vec<String>,
    /// Cached OS Music folder check, refreshed when opening Settings (avoids per-frame `stat`).
    pub(crate) default_music_folder: Option<PathBuf>,
    /// How many songs have lyrics from online, as of opening Settings.
    pub(crate) online_lyrics: usize,
    /// The button that deletes those was clicked once.
    pub(crate) confirm_lyrics_purge: bool,
    /// The id of the dropdown that is open.
    pub(crate) open_dropdown: Option<&'static str>,
    /// Extracted amplitude envelope for the playing track (`(track_id, waveform)`).
    pub(crate) waveform: Option<(u64, crate::audio::waveform::Waveform)>,
    /// Track id whose waveform is currently being decoded off-thread.
    pub(crate) waveform_loading: Option<u64>,
    /// Watches library folders for added/removed/changed files.
    pub(crate) folder_watcher: watcher::FolderWatcher,
}

/// How far a song table too wide for the window is slid sideways.
#[derive(Default)]
pub(crate) struct TableSlide {
    pub(crate) offset: f32,
    /// Where its header was pressed, and the offset then.
    pub(crate) grab: (f32, f32),
    /// The press turned into a drag, so it isn't a click on a column name.
    pub(crate) dragged: bool,
}

/// The full-screen view: cover, song and lyrics, over everything else.
#[derive(Default)]
pub(crate) struct FullView {
    pub(crate) open: bool,
    /// What the window was last told to be.
    pub(crate) window_is_full: bool,
    /// On its way up or down, on a phone.
    pub(crate) slide: Option<Slide>,
    /// The finger that's pulling it up or down.
    pub(crate) pull: Option<Pull>,
    /// One was put down where it could do so, but didn't move yet.
    pub(crate) may_pull_down: bool,
    /// On a phone, it shows the lyrics instead of the large cover.
    pub(crate) lyrics: bool,
    /// The song whose lyrics it's to show as soon as it has some.
    pub(crate) lyrics_asked: Option<u64>,
    /// Between those two.
    pub(crate) turn: Option<Slide>,
    pub(crate) cover_places: Rc<CoverPlaces>,
    /// The covers on their way sideways, on a phone.
    pub(crate) swipe: Option<CoverSwipe>,
    pub(crate) beside: Vec<Beside>,
    /// Held sideways, whether its menu was there when a finger last came down.
    pub(crate) menu_seen: bool,
    /// When it last started to come back.
    pub(crate) menu_woke: Option<Instant>,
    /// A tap while it was hidden, on the right half or the left one, and what it
    /// does if there isn't another.
    pub(crate) tapped: Option<(bool, gpui::Task<()>)>,
    /// Whether Android was told to leave it the whole screen.
    #[cfg(target_os = "android")]
    pub(crate) has_screen: bool,
    /// Whether Android was told that the player may be turned sideways.
    #[cfg(target_os = "android")]
    pub(crate) may_turn: bool,
    /// The playing song is the previous one, rather than a next one.
    pub(crate) went_back: bool,
}

impl FullView {
    /// It's open, or still closing.
    pub(crate) fn shown(&self) -> bool {
        self.open || self.slide.is_some()
    }
}

/// The song that the Lyrics page and full-screen view show. Trails the playing
/// one for the moment that takes to load, so everything changes at once.
pub(crate) struct ShownSong {
    pub(crate) track: Track,
    pub(crate) cover: Option<Arc<gpui::Image>>,
    /// Its width and height in pixels.
    pub(crate) cover_size: (u32, u32),
    /// Assumed until it's known.
    pub(crate) has_lyrics: bool,
    /// When the page was opened on this song, rather than changing to it.
    pub(crate) opened: Option<Instant>,
}

impl ShownSong {
    pub(crate) fn new(track: Track, cover: Option<Arc<gpui::Image>>, has_lyrics: bool) -> Self {
        Self {
            track,
            cover_size: cover
                .as_ref()
                .and_then(|cover| header_size(&cover.bytes))
                .unwrap_or((1, 1)),
            cover,
            has_lyrics,
            opened: None,
        }
    }
}

impl Drop for MusicPlayer {
    fn drop(&mut self) {
        self.flush_persistence();
    }
}

impl MusicPlayer {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = session::load();
        let (queue, position) = (session.queue, session.position);
        let loaded = Settings::load();
        let settings_saved = loaded.health == Health::Good && !session.moved;
        let mut settings = loaded.value;
        let saved_settings = settings_saved.then(|| settings.clone());

        let mut notices = Notices::default();
        let engine = AudioEngine::new(settings.output_device.as_deref())
            .map_err(|err| notices.problem(format!("{err:#}")))
            .ok();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if this.update(cx, MusicPlayer::tick).is_err() {
                    break;
                }
            }
        })
        .detach();

        #[cfg(target_os = "android")]
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.check_file_access(cx);
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        window.set_rem_size(px(BASE_REM));
        window.focus(&focus_handle, cx);
        let loaded = LIBRARY.load::<LibraryStore>();
        let library_health = loaded.health;
        let mut library_store = loaded.value;
        let library_news = match library_health {
            Health::Good | Health::Missing => None,
            Health::Repaired => Some("Part of your library file was damaged. The rest was kept."),
            Health::Restored => Some("Your library file was damaged. Its backup was used."),
            Health::Lost => Some("Your library file was damaged and had no backup."),
        };

        // First-run migration: carry over any tracks from the old playlist into
        // the library, and auto-connect the user's OS Music folder if present.
        let mut migrated = false;
        if !settings.library_initialized {
            settings.library_initialized = true;
            if library_health == Health::Missing {
                for p in &queue.songs {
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
        let picker_scroll = UniformListScrollHandle::new();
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
            meta_loading: None,
            notices,
            focus_handle,
            volume_before_mute: 0.7,
            nav: NavView::Songs,
            last_non_lyrics_view: NavView::Songs,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            library_store,
            library_dirty: migrated || library_news.is_some(),
            library_found_since: None,
            measuring_loudness: false,
            loudness_tried: HashSet::new(),
            loudness_backlog: Vec::new(),
            loudness_stale: HashSet::new(),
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
            player_bar_bounds: Rc::default(),
            shown_progress: (0, 0, 0),
            wolf_pokes: (0, None),
            volume_bounds: Rc::default(),
            color_sv_bounds: Rc::default(),
            color_hue_bounds: Rc::default(),
            color_picker: None,
            lyrics_anim,
            window_title: String::new(),
            media_keys: MediaKeys::new(window),
            anim_origin: Instant::now(),
            context_menu: None,
            menu_sheet: None,
            drag: None,
            song_touch: Default::default(),
            selection: Selection::default(),
            playlist_scroll: playlist_scroll.clone(),
            picker_scroll: picker_scroll.clone(),
            picker_smooth: SmoothScroll::new(picker_scroll.0.borrow().base_handle.clone()),
            library_scroll: library_scroll.clone(),
            songs_from: Rc::default(),
            grid_scroll: grid_scroll.clone(),
            playlist_smooth: SmoothScroll::new(playlist_scroll.0.borrow().base_handle.clone()),
            library_smooth: SmoothScroll::new(library_scroll.0.borrow().base_handle.clone()),
            grid_smooth: SmoothScroll::new(grid_scroll.0.borrow().base_handle.clone()),
            lyrics_smooth: SmoothScroll::new(lyrics_scroll),
            settings_smooth: SmoothScroll::new(ScrollHandle::new()),
            stats_smooth: SmoothScroll::new(ScrollHandle::new()),
            info_smooth: SmoothScroll::new(ScrollHandle::new()),
            show_credits: false,
            credits_smooth: SmoothScroll::new(ScrollHandle::new()),
            artist_albums_smooth: SmoothScroll::across(ScrollHandle::new()),
            sidebar_smooth: SmoothScroll::new(ScrollHandle::new()),
            dialogs: Default::default(),
            info_modal: None,
            tag_editor: None,
            tag_editor_id: 0,
            editor_smooth: SmoothScroll::new(ScrollHandle::new()),
            cover_smooth: SmoothScroll::new(ScrollHandle::new()),
            swapping_files: 0,
            lyrics_sync_open: false,
            lyrics_editor: None,
            lyrics_lookup: None,
            lyrics_matches: None,
            song_picker: None,
            playlist_deletion: None,
            lyrics_swap: None,
            lyrics_entered: None,
            page_change: None,
            picking_playlist_icon: None,
            custom_covers: HashMap::new(),
            crop_editor: None,
            cover_viewer: None,
            scrollbar_grab: 0.,
            window_width: 0.,
            window_height: 0.,
            scale_factor: 1.,
            window_insets: gpui::Edges::default(),
            #[cfg(target_os = "android")]
            file_access: crate::android::files::Access::now(),
            #[cfg(target_os = "android")]
            keyboard: Default::default(),
            tints: tints::Tints::default(),
            cover_slide: None,
            table_slide: TableSlide::default(),
            rename_edit: None,
            rename_layout: Default::default(),
            rename_bounds: Default::default(),
            decoded_images: DecodedImages::new(decoded_images::MAX_DECODED),
            lyrics_bg: LyricsBgState::new(palette().accent),
            backdrop_layer: None,
            spectrum: Spectrum::default(),
            liquid_pacer: FramePacer::default(),
            wipe_pacer: FramePacer::default(),
            lyrics_frame: lyrics::LyricsFrame::default(),
            awaiting_lyrics_frame: false,
            full_view: FullView::default(),
            pointer: None,
            shown_song: None,
            song_wait: None,
            queue_source: QueueSource::default(),
            shuffle: settings.shuffle,
            repeat: settings.repeat,
            history: std::collections::VecDeque::new(),
            rng: Rng::from_time(),
            starts_over: None,
            play_log: Default::default(),
            saved_settings: Saved::new(&SETTINGS, "settings", saved_settings),
            saved_queue: Saved::new(&QUEUE, "the queue", session.saved.then(|| queue.clone())),
            queue_rev: 0,
            saved_queue_rev: None,
            saved_position: Saved::new(
                &POSITION,
                "your place in the song",
                session.saved.then(|| position.clone()),
            ),
            settings: settings.clone(),
            cli_session: false,
            show_settings: false,
            save_countdown: 10,
            playing_bars: Default::default(),
            wiped_line: Default::default(),
            wipe_layer: None,
            title_scroll: Default::default(),
            artist_scroll: Default::default(),
            gapless_preparing: None,
            output_devices: Vec::new(),
            default_music_folder: None,
            online_lyrics: 0,
            confirm_lyrics_purge: false,
            open_dropdown: None,
            waveform: None,
            waveform_loading: None,
            folder_watcher: watcher::FolderWatcher::default(),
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
                Some("--settings") => player.open_settings(cx),
                _ => paths.push(PathBuf::from(arg)),
            }
        }

        // Show what the last scan found, then look for changes in the background.
        player.show_saved_library(cx);
        player.rescan_library(cx);
        player.preload_custom_covers(cx);

        if paths.is_empty() && settings.restore_playlist {
            // Asking a slow drive about each song would hold up the window.
            // The scan takes out library songs that turn out to be gone.
            let mut audio = Vec::new();
            for path in &queue.songs {
                if player.library_by_path.contains_key(path) {
                    audio.push(path.clone());
                } else {
                    collect_audio_paths(path, &mut audio, 0);
                }
            }
            player.queue_source = queue.source.clone().unwrap_or_else(|| {
                // Older versions kept the whole list in the queue.
                QueueSource::Songs(audio.clone())
            });
            player.add_queue_paths(audio, false, cx);
            player.current = position
                .song
                .as_ref()
                .and_then(|path| player.tracks.iter().position(|t| &t.path == path));
            match player.current {
                Some(0) => {
                    let waiting = queue.songs.iter().skip(1);
                    let waiting = waiting.take(queue.added_by_hand);
                    let count = waiting
                        .filter(|p| player.library_by_path.contains_key(*p) || p.exists())
                        .count();
                    for track in player.tracks.iter_mut().skip(1).take(count) {
                        track.by_hand = true;
                        track.transient = true;
                    }
                }
                // Older versions could have songs above the playing one.
                Some(ix) => player.start_queue_at(ix),
                None => {}
            }
            if let Some(cur) = player.current {
                let path = &player.tracks[cur].path;
                if let Some(cached) = player.library_store.tag_cache.get(path) {
                    player.duration = cached.duration_ms.map(Duration::from_millis);
                }
                if position.position_ms > 0 {
                    let pos = Duration::from_millis(position.position_ms);
                    player.position = pos;
                    player.restored_resume_pos = Some(pos);
                }
                // So that its lyrics, cover and colors are there before it plays.
                let track = &player.tracks[cur];
                player.load_metadata(track.id, track.path.clone(), cx);
            }
        } else if !paths.is_empty() {
            player.cli_session = true;
            player.nav = NavView::Queue;
            player.last_non_lyrics_view = NavView::Queue;
            let mut audio = Vec::new();
            for path in paths {
                collect_audio_paths(&path, &mut audio, 0);
            }
            player.queue_source = QueueSource::Songs(audio.clone());
            player.add_queue_paths(audio, true, cx);
            if player.shuffle {
                player.shuffle_queue();
            }
        }

        if let Some(news) = library_news {
            player.notices.problem(news);
        }
        if open_lyrics {
            player.nav = NavView::Lyrics;
        }
        if autoplay && !player.tracks.is_empty() {
            player.play_index(player.current.unwrap_or(0), cx);
        }
        player
    }
}
