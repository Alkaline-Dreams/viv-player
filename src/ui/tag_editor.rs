//! The song editor: every tag, and cover art for one song or its whole album.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui::{
    AnyElement, AsyncApp, ClipboardItem, Context, Div, ExternalPaths, Hsla, Image, Keystroke,
    MouseButton, MouseDownEvent, ObjectFit, PathPromptOptions, ScrollEvent, SharedString, Stateful,
    WeakEntity, div, point, prelude::*, px, relative, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView, SliderKind},
    },
    files::{file_title, needed_to_save},
    format::format_count,
    library::{self, AlbumKey, CachedTags},
    settings::palette,
    tags::{
        metadata::{self, BasicTags},
        tag_write::{self, ArtEdit, Edit, Field, TagKey, TagSheet},
    },
    theme::{BG, CORNER, DIM, ERROR, MUTED, PANEL, TEXT, TRACK_BG, scaled},
    ui::{
        controls::{dialog_backdrop, dialog_card, page_bar, pill, section},
        decoded_images::art,
        dialogs::Dialog,
        icons::{Icon, icon},
        text_edit::{EditOutcome, FieldLayout, TextEdit},
        widgets::{action_btn, name_field},
    },
};

/// One tag's text box.
pub(crate) struct TagBox {
    key: TagKey,
    label: SharedString,
    original: String,
    pub(crate) edit: TextEdit,
    layout: Rc<RefCell<FieldLayout>>,
}

impl TagBox {
    pub(crate) fn new(key: TagKey, label: SharedString, value: String) -> Self {
        let mut edit = TextEdit::new_selected(
            &value,
            // Never so short that loading a value would cut it.
            tag_write::MAX_VALUE_CHARS.max(value.chars().count()),
        );
        edit.set_cursor(0, false);
        Self {
            key,
            label,
            original: value,
            edit,
            layout: Rc::default(),
        }
    }

    pub(crate) fn changed(&self) -> bool {
        self.edit.text().trim() != self.original
    }
}

enum Stage {
    Loading,
    Ready,
    Saving {
        done: usize,
        total: usize,
    },
    /// The file couldn't be read.
    Failed(SharedString),
}

pub(crate) struct TagEditor {
    /// Tells a late background result which editor it was for.
    id: u64,
    path: PathBuf,
    heading: SharedString,
    /// Songs of the same album, this one included.
    album: Vec<PathBuf>,
    /// Opened for an album: cover art only, for all its songs.
    album_only: bool,
    pub(crate) boxes: Vec<TagBox>,
    hidden: usize,
    /// Tags that can be added, with their labels.
    addable: Vec<(TagKey, &'static str)>,
    cover: Option<Arc<Image>>,
    new_art: ArtEdit,
    new_cover: Option<Arc<Image>>,
    /// Put the new cover on every song of the album.
    whole_album: bool,
    stage: Stage,
    problem: Option<SharedString>,
    confirm_discard: bool,
}

impl TagEditor {
    fn art_changed(&self) -> bool {
        !matches!(self.new_art, ArtEdit::Keep)
    }

    pub(crate) fn changed(&self) -> bool {
        self.art_changed() || self.boxes.iter().any(TagBox::changed)
    }

    pub(super) fn loading(&self) -> bool {
        matches!(self.stage, Stage::Loading)
    }

    fn saving(&self) -> bool {
        matches!(self.stage, Stage::Saving { .. })
    }

    /// The edits to write, or what's wrong with them.
    pub(crate) fn edits(&self) -> Result<Vec<Edit>, String> {
        self.boxes
            .iter()
            .filter(|b| b.changed())
            .map(|b| {
                let text = b.edit.text().trim();
                if matches!(b.key, TagKey::Field(f) if f.is_count()) && !text.is_empty() {
                    let n: u32 = text
                        .parse()
                        .map_err(|_| format!("{} has to be a whole number.", b.label))?;
                    return Ok((b.key.clone(), n.to_string()));
                }
                Ok((b.key.clone(), text.to_string()))
            })
            .collect()
    }
}

/// How many songs of an album are written at the same time. More than this keeps
/// the drive busier without finishing sooner.
const SAVES_AT_ONCE: usize = 4;

/// One file to write.
struct Job {
    path: PathBuf,
    edits: Vec<Edit>,
    art: ArtEdit,
    /// The song keeps a cover of its own, apart from its album's.
    own_art: Option<bool>,
}

/// What was playing when its file had to be let go for a moment.
pub(crate) struct Paused {
    track_id: u64,
    position: Duration,
    paused: bool,
}

/// What a saved file holds now.
struct Saved {
    tags: BasicTags,
    stamp: Option<(u64, u64)>,
    /// Set when the art changed: the new thumbnail, if there is one.
    thumb: Option<Option<(u64, Arc<Image>)>>,
}

/// The cover is as tall as the three fields beside it.
const COVER_SIZE: f32 = 215.;
/// The same when it's above them, on a phone.
const COVER_ABOVE: f32 = 224.;

/// On a phone it's a page rather than a window.
const FULL_PAGE: bool = cfg!(target_os = "android");

impl MusicPlayer {
    /// A dialog that takes over the keyboard shortcuts is open.
    pub(crate) fn dialog_open(&self) -> bool {
        self.info_modal.is_some()
            || self.tag_editor.is_some()
            || self.crop_editor.is_some()
            || self.cover_viewer.is_some()
            || self.lyrics_editor.is_some()
            || self.lyrics_matches.is_some()
            || self.song_picker.is_some()
            || self.playlist_deletion.is_some()
    }

    // ---------- opening and closing ----------

    pub(crate) fn open_tag_editor(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let lib = self
            .library_by_path
            .get(&path)
            .map(|&ix| &self.library_tracks[ix]);
        let heading = lib.map_or_else(|| file_title(&path).into(), |t| t.title.clone());
        let album = lib
            .filter(|t| t.album.is_some())
            .map(|t| self.album_paths(&library::album_key_for(t)))
            .unwrap_or_default();
        self.show_tag_editor(path, heading, album, false, cx);
    }

    /// Edit the cover of a whole album.
    pub(crate) fn open_album_cover_editor(&mut self, key: &AlbumKey, cx: &mut Context<Self>) {
        let album = self.album_paths(key);
        let Some(first) = album.first().cloned() else {
            return;
        };
        let heading = self
            .library_by_path
            .get(&first)
            .map(|&ix| self.library_tracks[ix].display_album().to_string())
            .unwrap_or_default();
        self.show_tag_editor(first, heading.into(), album, true, cx);
    }

    fn album_paths(&self, key: &AlbumKey) -> Vec<PathBuf> {
        self.library_tracks
            .iter()
            .filter(|t| library::album_key_for(t) == *key)
            .map(|t| t.path.clone())
            .collect()
    }

    fn show_tag_editor(
        &mut self,
        path: PathBuf,
        heading: SharedString,
        album: Vec<PathBuf>,
        album_only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.tag_editor.as_ref().is_some_and(TagEditor::saving) {
            return;
        }
        self.context_menu = None;
        self.dismiss(Dialog::TrackInfo);
        self.dismiss(Dialog::Settings);
        self.active_input = None;
        self.tag_editor_id += 1;
        let id = self.tag_editor_id;
        self.tag_editor = Some(TagEditor {
            id,
            path: path.clone(),
            heading,
            album,
            album_only,
            boxes: Vec::new(),
            hidden: 0,
            addable: Vec::new(),
            cover: None,
            new_art: ArtEdit::Keep,
            new_cover: None,
            whole_album: album_only,
            stage: Stage::Loading,
            problem: None,
            confirm_discard: false,
        });
        self.editor_smooth.handle.set_offset(point(px(0.), px(0.)));
        self.editor_smooth.sync();
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { (tag_write::load(&path), metadata::current_cover(&path)) });
        cx.spawn(async move |this, cx| {
            let (sheet, cover) = task.await;
            this.update(cx, |this, cx| {
                let Some(ed) = this.tag_editor.as_mut().filter(|ed| ed.id == id) else {
                    return;
                };
                ed.cover = cover;
                match sheet {
                    Ok(sheet) => ed.fill(sheet),
                    Err(err) => ed.stage = Stage::Failed(format!("{err:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Close, asking first if something would be lost.
    pub(crate) fn request_close_tag_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.tag_editor.as_mut() else {
            return;
        };
        if ed.saving() {
            return;
        }
        if ed.changed() && !ed.confirm_discard {
            ed.confirm_discard = true;
        } else {
            self.close_tag_editor();
        }
        cx.notify();
    }

    fn close_tag_editor(&mut self) {
        self.dismiss(Dialog::TagEditor);
        if matches!(self.active_input, Some(ActiveInput::Tag(_))) {
            self.active_input = None;
        }
    }

    // ---------- typing ----------

    pub(crate) fn tag_key_down(&mut self, ix: usize, ks: &Keystroke, cx: &mut Context<Self>) {
        let Some(ed) = self.tag_editor.as_mut().filter(|ed| !ed.saving()) else {
            return;
        };
        if ks.key == "tab" {
            let len = ed.boxes.len();
            let to = if ks.modifiers.shift {
                ix + len - 1
            } else {
                ix + 1
            } % len.max(1);
            self.focus_tag(to);
            cx.notify();
            return;
        }
        if ks.key == "s" && ks.modifiers.control {
            self.save_tag_editor(cx);
            return;
        }
        let Some(field) = ed.boxes.get_mut(ix) else {
            return;
        };
        match field.edit.handle_key(ks) {
            EditOutcome::Commit => self.save_tag_editor(cx),
            EditOutcome::Cancel => self.active_input = None,
            EditOutcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            EditOutcome::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    field.edit.insert(text.trim());
                }
                ed.edited();
            }
            EditOutcome::Changed => ed.edited(),
            EditOutcome::Moved | EditOutcome::Ignored => {}
        }
        cx.notify();
    }

    /// Give the file a box for a tag it doesn't have yet.
    fn add_tag(&mut self, ix: usize) {
        let Some(ed) = self.tag_editor.as_mut().filter(|ed| !ed.saving()) else {
            return;
        };
        if ix < ed.addable.len() {
            let (key, label) = ed.addable.remove(ix);
            ed.boxes.push(TagBox::new(key, label.into(), String::new()));
            self.active_input = Some(ActiveInput::Tag(ed.boxes.len() - 1));
        }
    }

    /// Move to a box with all of it selected, scrolling it into view.
    fn focus_tag(&mut self, ix: usize) {
        let Some(field) = self.tag_editor.as_mut().and_then(|ed| ed.boxes.get_mut(ix)) else {
            return;
        };
        field.edit.select_all();
        self.active_input = Some(ActiveInput::Tag(ix));
        self.scroll_to_tag(ix);
    }

    pub(crate) fn scroll_to_tag(&mut self, ix: usize) {
        let Some(field) = self.tag_editor.as_ref().and_then(|ed| ed.boxes.get(ix)) else {
            return;
        };
        let (top, bottom) = {
            let l = field.layout.borrow();
            (l.top, l.bottom)
        };
        // Leave room for the label above the box.
        self.editor_smooth.bring_into_view(top - 40., bottom + 16.);
    }

    fn tag_mouse_down(&mut self, ix: usize, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.note_field_tap();
        let Some(ed) = self.tag_editor.as_mut().filter(|ed| !ed.saving()) else {
            return;
        };
        let Some(field) = ed.boxes.get_mut(ix) else {
            return;
        };
        self.active_input = Some(ActiveInput::Tag(ix));
        let at = field.layout.borrow().index_at(f32::from(ev.position.x));
        if let Some(i) = at {
            match ev.click_count {
                0 | 1 => {
                    field.edit.set_cursor(i, ev.modifiers.shift);
                    self.dragging = Some(SliderKind::TagSelect(ix));
                }
                2 => field.edit.select_word_at(i),
                _ => field.edit.select_all(),
            }
        }
        cx.notify();
    }

    pub(crate) fn tag_drag_select(&mut self, ix: usize, x: f32, cx: &mut Context<Self>) {
        let Some(field) = self.tag_editor.as_mut().and_then(|ed| ed.boxes.get_mut(ix)) else {
            return;
        };
        let at = field.layout.borrow().index_at(x);
        if let Some(i) = at {
            field.edit.set_cursor(i, true);
            cx.notify();
        }
    }

    // ---------- cover art ----------

    fn prompt_cover(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose cover image".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.use_cover_file(path, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Load an image as the new cover (from the file picker, or dropped in).
    pub(crate) fn use_cover_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(id) = self
            .tag_editor
            .as_ref()
            .filter(|ed| !ed.saving())
            .map(|ed| ed.id)
        else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let cover = tag_write::load_cover(&path)?;
            let preview = metadata::cover_art(&cover.data);
            anyhow::Ok((cover, preview))
        });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            this.update(cx, |this, cx| {
                let Some(ed) = this
                    .tag_editor
                    .as_mut()
                    .filter(|ed| ed.id == id && !ed.saving())
                else {
                    return;
                };
                match loaded {
                    Ok((cover, preview)) => {
                        ed.new_art = ArtEdit::Set(cover);
                        ed.new_cover = preview;
                        ed.edited();
                    }
                    Err(err) => ed.problem = Some(format!("{err:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---------- saving ----------

    fn save_tag_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.tag_editor.as_mut() else {
            return;
        };
        if !matches!(ed.stage, Stage::Ready) {
            return;
        }
        if !ed.changed() {
            self.close_tag_editor();
            cx.notify();
            return;
        }
        let edits = match ed.edits() {
            Ok(edits) => edits,
            Err(problem) => {
                ed.problem = Some(problem.into());
                cx.notify();
                return;
            }
        };
        let to_album = ed.art_changed() && ed.whole_album && !ed.album.is_empty();
        let mut jobs = vec![Job {
            path: ed.path.clone(),
            edits,
            art: ed.new_art.clone(),
            own_art: ed.art_changed().then_some(!to_album),
        }];
        if to_album {
            let others = ed.album.iter().filter(|p| **p != ed.path);
            jobs.extend(others.map(|p| Job {
                path: p.clone(),
                edits: Vec::new(),
                art: ed.new_art.clone(),
                own_art: Some(false),
            }));
        }
        let (id, total) = (ed.id, jobs.len());
        ed.stage = Stage::Saving { done: 0, total };
        ed.problem = None;
        ed.confirm_discard = false;
        self.active_input = None;
        let old_album = self
            .library_by_path
            .get(&jobs[0].path)
            .map(|&ix| library::album_key_for(&self.library_tracks[ix]));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let edited = jobs[0].path.clone();
            let waiting = Rc::new(RefCell::new(jobs.into_iter().enumerate()));
            let savers: Vec<_> = (0..SAVES_AT_ONCE.min(total))
                .map(|_| {
                    let (this, waiting) = (this.clone(), waiting.clone());
                    cx.spawn(async move |cx| save_waiting(&this, id, &waiting, cx).await)
                })
                .collect();
            let mut failed = Vec::new();
            for saver in savers {
                failed.extend(saver.await);
            }
            // In the album's order, whichever finished first.
            failed.sort_by_key(|(n, ..)| *n);
            this.update(cx, |this, cx| {
                this.invalidate_view_cache();
                this.follow_album(old_album, &edited);
                if failed.is_empty() {
                    this.close_tag_editor();
                } else if let Some(ed) = this.tag_editor.as_mut().filter(|ed| ed.id == id) {
                    ed.stage = Stage::Ready;
                    let (_, path, why) = &failed[0];
                    let why = needed_to_save().unwrap_or(why);
                    ed.problem = Some(
                        if total == 1 {
                            format!("Not saved. {why}")
                        } else {
                            format!(
                                "{} of {total} songs weren't saved. {}: {why}",
                                failed.len(),
                                file_title(path),
                            )
                        }
                        .into(),
                    );
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Renaming an album while looking at it would leave an empty page:
    /// follow the song to the album's new name.
    fn follow_album(&mut self, old: Option<AlbumKey>, edited: &Path) {
        if let (NavView::AlbumDetail(open), Some(old)) = (&self.nav, old)
            && *open == old
            && !self
                .library_tracks
                .iter()
                .any(|t| library::album_key_for(t) == old)
            && let Some(&ix) = self.library_by_path.get(edited)
        {
            self.nav = NavView::AlbumDetail(library::album_key_for(&self.library_tracks[ix]));
        }
    }

    pub(crate) fn saving_tags(&self) -> bool {
        self.tag_editor.as_ref().is_some_and(TagEditor::saving)
    }

    /// Close the audio file if `path` is the one playing, so Windows lets it
    /// be replaced.
    fn release_playing(&mut self, path: &Path) -> Option<Paused> {
        self.cancel_gapless();
        if let Some(engine) = &self.engine {
            engine.end_crossfade();
        }
        let track = self.current_track().filter(|t| t.path == path)?;
        let engine = self.engine.as_ref().filter(|_| self.active)?;
        let held = Paused {
            track_id: track.id,
            position: engine.position(),
            paused: engine.is_paused(),
        };
        engine.stop();
        self.swapping_files += 1;
        Some(held)
    }

    /// Pick playback up where [`Self::release_playing`] left it.
    fn resume_playing(&mut self, held: Paused, path: &Path) {
        self.swapping_files -= 1;
        let still = self.current_track().is_some_and(|t| t.id == held.track_id);
        let Some(engine) = self.engine.as_ref().filter(|_| self.active && still) else {
            return;
        };
        if held.paused {
            engine.mute(true);
        }
        match engine.load(path, self.gain_for(path), Duration::ZERO) {
            Ok(_) => {
                let _ = engine.seek(held.position);
                self.position = held.position;
                if held.paused {
                    engine.pause();
                }
            }
            Err(err) => {
                self.active = false;
                self.notices.problem(format!("{err:#}"));
            }
        }
        if held.paused
            && let Some(engine) = &self.engine
        {
            engine.mute(false);
        }
    }

    /// Show a saved file's new tags and cover everywhere, without a rescan.
    fn apply_saved(
        &mut self,
        path: &Path,
        saved: Saved,
        own_art: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if let Some(own) = own_art {
            if own {
                self.library_store.own_art.insert(path.to_path_buf());
            } else {
                self.library_store.own_art.remove(path);
            }
        }
        let title: SharedString = file_title(path).into();
        let Saved { tags, stamp, thumb } = saved;
        if let Some(&ix) = self.library_by_path.get(path) {
            let track = &mut self.library_tracks[ix];
            track.title = title.clone();
            track.apply_tags(tags.clone());
            track.own_art = self.library_store.own_art.contains(path);
            if let Some(thumb) = &thumb {
                track.no_art = thumb.is_none();
                track.thumb_key = thumb.as_ref().map(|(key, _)| *key);
                track.thumb = thumb.as_ref().map(|(_, image)| image.clone());
            }
            if let Some(stamp) = stamp {
                let mut cached = CachedTags::from_basic(&tags, stamp);
                cached.thumb_key = track.thumb_key;
                cached.no_art = track.no_art;
                self.library_store
                    .tag_cache
                    .insert(path.to_path_buf(), cached);
            }
        }
        // Only the tags changed, so the song is as loud as it was.
        if let Some(stamp) = stamp
            && let Some(loudness) = self.library_store.loudness.get_mut(path)
        {
            loudness.stamp = stamp;
        }
        for track in self.tracks.iter_mut().filter(|t| t.path == path) {
            track.title = title.clone();
            track.apply_tags(&tags);
            if let Some(thumb) = &thumb {
                track.thumb = thumb.as_ref().map(|(_, image)| image.clone());
            }
        }
        self.mark_library_dirty();
        self.invalidate_view_cache();
        if thumb.is_some()
            && let Some(track) = self.current_track()
            && track.path == path
        {
            self.load_metadata(track.id, path.to_path_buf(), cx);
        }
        cx.notify();
    }
}

impl TagEditor {
    pub(crate) fn fill(&mut self, sheet: TagSheet) {
        self.hidden = sheet.hidden;
        self.addable = sheet.addable;
        self.boxes = sheet
            .values
            .into_iter()
            .map(|v| TagBox::new(v.key, v.label.into(), v.value))
            .collect();
        self.stage = Stage::Ready;
    }

    fn edited(&mut self) {
        self.problem = None;
        self.confirm_discard = false;
    }

    /// What it's doing or needs to know, and in which color.
    fn news(&self) -> Option<(SharedString, u32)> {
        if let Stage::Saving { done, total } = self.stage {
            let text = if total == 1 {
                "Saving…".into()
            } else {
                format!("Saved {done} of {total} songs…").into()
            };
            Some((text, MUTED))
        } else if self.confirm_discard {
            Some(("You have unsaved changes.".into(), TEXT))
        } else {
            self.problem.clone().map(|problem| (problem, ERROR))
        }
    }

    fn warning(&self) -> &'static str {
        if self.album_only {
            "Saving changes the music files themselves."
        } else {
            "Saving changes the music file itself."
        }
    }
}

fn save_button(ed: &TagEditor, cx: &mut Context<MusicPlayer>) -> Option<Stateful<Div>> {
    matches!(ed.stage, Stage::Ready).then(|| {
        action_btn("tag-save", None, "Save", true)
            .when(!ed.changed(), |b| b.opacity(0.45))
            .on_click(cx.listener(|this, _, _, cx| this.save_tag_editor(cx)))
    })
}

/// Save songs from `waiting` until there are none left. Returns those that
/// weren't saved, by place in the list, and why.
async fn save_waiting(
    this: &WeakEntity<MusicPlayer>,
    id: u64,
    waiting: &RefCell<impl Iterator<Item = (usize, Job)>>,
    cx: &mut AsyncApp,
) -> Vec<(usize, PathBuf, String)> {
    let mut failed = Vec::new();
    loop {
        let Some((n, job)) = waiting.borrow_mut().next() else {
            return failed;
        };
        let path = job.path.clone();
        if let Err(err) = save_one(this, job, cx).await {
            failed.push((n, path, format!("{err:#}")));
        }
        this.update(cx, |this, cx| {
            if let Some(ed) = this.tag_editor.as_mut().filter(|ed| ed.id == id)
                && let Stage::Saving { done, .. } = &mut ed.stage
            {
                *done += 1;
            }
            cx.notify();
        })
        .ok();
    }
}

async fn save_one(
    this: &WeakEntity<MusicPlayer>,
    job: Job,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let Job {
        path,
        edits,
        art,
        own_art,
    } = job;
    let prepared = {
        let path = path.clone();
        cx.background_executor()
            .spawn(async move { tag_write::prepare(&path, &edits, &art) })
            .await?
    };
    let held = this.update(cx, |this, _| this.release_playing(&path))?;
    let swapped = cx
        .background_executor()
        .spawn(async move { prepared.commit() })
        .await;
    if let Some(held) = held {
        this.update(cx, |this, _| this.resume_playing(held, &path))?;
    }
    swapped?;

    let saved = {
        let path = path.clone();
        let art_changed = own_art.is_some();
        cx.background_executor()
            .spawn(async move {
                Saved {
                    tags: metadata::read_tags_only(&path),
                    stamp: library::file_stamp(&path),
                    thumb: art_changed.then(|| metadata::read_thumb_with_key(&path)),
                }
            })
            .await
    };
    this.update(cx, |this, cx| this.apply_saved(&path, saved, own_art, cx))?;
    Ok(())
}

// ---------- drawing ----------

impl MusicPlayer {
    pub(crate) fn render_tag_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ed = self.tag_editor.as_ref()?;
        let title = if ed.album_only {
            "Album cover"
        } else {
            "Edit song"
        };

        let title_bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_5()
            .pt_5()
            .pb_3()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(ed.heading.clone()),
                    ),
            );

        let content: AnyElement = match &ed.stage {
            Stage::Loading => div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(rgb(MUTED))
                .child("Reading tags…")
                .into_any_element(),
            Stage::Failed(why) => div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(rgb(ERROR))
                .child(why.clone())
                .into_any_element(),
            Stage::Ready | Stage::Saving { .. } => self.render_tag_form(ed, cx),
        };

        let body = div()
            .id("tag-editor-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.editor_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.editor_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .map(|d| if FULL_PAGE { d.p_4() } else { d.px_5().pb_4() })
            .child(content);

        let leave_box = |this: &mut Self, cx: &mut Context<Self>| {
            this.active_input = None;
            cx.notify();
        };
        if FULL_PAGE {
            let bar = page_bar(
                "tag-back",
                title,
                Some(ed.heading.clone()),
                Self::request_close_tag_editor,
                cx,
            );
            let page = div()
                .id("tag-editor-page")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        leave_box(this, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(bar.children(save_button(ed, cx)))
                .children(self.render_tag_news(ed, cx))
                .child(body);
            return Some(self.place_page(Dialog::TagEditor, page));
        }
        let card = dialog_card("tag-editor-card", leave_box, cx)
            .w(px(scaled(if ed.album_only { 520. } else { 700. })))
            .max_w(relative(0.94))
            .max_h(relative(0.92))
            .child(title_bar)
            .child(body)
            .child(self.render_tag_footer(ed, cx));

        let backdrop = dialog_backdrop("tag-editor-backdrop", Self::request_close_tag_editor, cx)
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                if let Some(image) = dropped.paths().first() {
                    this.use_cover_file(image.clone(), cx);
                }
            }));
        Some(self.place_dialog(Dialog::TagEditor, backdrop, card))
    }

    /// What there is to say, under the bar of the page.
    fn render_tag_news(&self, ed: &TagEditor, cx: &mut Context<Self>) -> Option<Div> {
        let (text, color) = ed.news()?;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_2()
                .bg(rgb(PANEL))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(rgb(color))
                        .child(text),
                )
                .when(ed.confirm_discard, |d| {
                    d.child(
                        pill("tag-discard", "Discard", false).on_click(
                            cx.listener(|this, _, _, cx| this.request_close_tag_editor(cx)),
                        ),
                    )
                }),
        )
    }

    fn render_tag_footer(&self, ed: &TagEditor, cx: &mut Context<Self>) -> Div {
        let note = ed.news().unwrap_or((ed.warning().into(), MUTED));
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_4()
            .border_t_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(note.1))
                    .child(note.0),
            )
            .when(!ed.saving(), |d| {
                let label = if ed.confirm_discard {
                    "Discard"
                } else {
                    "Cancel"
                };
                d.child(
                    action_btn("tag-cancel", None, label, false)
                        .flex_none()
                        .on_click(cx.listener(|this, _, _, cx| this.request_close_tag_editor(cx))),
                )
            })
            .children(save_button(ed, cx))
    }

    fn render_tag_form(&self, ed: &TagEditor, cx: &mut Context<Self>) -> AnyElement {
        let form = div()
            .flex()
            .flex_col()
            .gap_3()
            .when(ed.saving(), |d| d.opacity(0.55))
            // Sideways, the fields stay near each other.
            .when(FULL_PAGE, |d| d.w_full().max_w(px(scaled(700.))).mx_auto());
        let warning = FULL_PAGE.then(|| {
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .when(ed.album_only, gpui::Styled::text_center)
                .child(ed.warning())
        });
        if ed.album_only {
            return form
                .child(self.render_cover_row(ed, None, cx))
                .children(warning)
                .into_any_element();
        }
        let tall = self.compact_layout();
        let field = |f: Field, cx: &mut Context<Self>| -> Div {
            let ix = ed.boxes.iter().position(|b| b.key == TagKey::Field(f));
            div()
                .min_w_0()
                .children(ix.map(|ix| self.render_tag_box(ed, ix, cx)))
        };
        let row = || div().flex().gap_3();
        let extras: Vec<usize> = (0..ed.boxes.len())
            .filter(|&i| !matches!(ed.boxes[i].key, TagKey::Field(_)))
            .collect();

        let form = if tall {
            // One under the other, and only short ones side by side.
            let pair = |a: Field, b: Field, cx: &mut Context<Self>| {
                row()
                    .child(field(a, cx).flex_1())
                    .child(field(b, cx).flex_1())
            };
            form.child(self.render_cover_row(ed, None, cx))
                .child(field(Field::Title, cx))
                .child(field(Field::Artist, cx))
                .child(field(Field::Album, cx))
                .child(field(Field::AlbumArtist, cx))
                .child(pair(Field::Year, Field::Genre, cx))
                .child(pair(Field::Track, Field::TrackTotal, cx))
                .child(pair(Field::Disc, Field::DiscTotal, cx))
                .child(field(Field::Composer, cx))
                .child(pair(Field::Label, Field::Bpm, cx))
        } else {
            let names = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(field(Field::Title, cx))
                .child(field(Field::Artist, cx))
                .child(field(Field::AlbumArtist, cx));
            form.child(self.render_cover_row(ed, Some(names), cx))
                .child(
                    row()
                        .child(field(Field::Album, cx).flex_1())
                        .child(field(Field::Year, cx).w(px(scaled(150.)))),
                )
                .child(
                    row()
                        .child(field(Field::Genre, cx).flex_1())
                        .child(field(Field::Composer, cx).flex_1()),
                )
                .child(
                    row()
                        .child(field(Field::Track, cx).flex_1())
                        .child(field(Field::TrackTotal, cx).flex_1())
                        .child(field(Field::Disc, cx).flex_1())
                        .child(field(Field::DiscTotal, cx).flex_1()),
                )
                .child(
                    row()
                        .child(field(Field::Label, cx).flex_1())
                        .child(field(Field::Bpm, cx).w(px(scaled(150.)))),
                )
        };
        let columns = if tall { 1 } else { 2 };
        form.child(field(Field::Comment, cx))
            .when(!extras.is_empty(), |d| {
                d.child(section("Other tags"))
                    .children(extras.chunks(columns).map(|pair| {
                        row()
                            .children(pair.iter().map(|&ix| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.render_tag_box(ed, ix, cx))
                            }))
                            // A lone last one keeps to its column.
                            .when(pair.len() < columns, |d| d.child(div().flex_1()))
                    }))
            })
            .when(!ed.addable.is_empty(), |d| {
                d.child(section("Add a tag"))
                    .child(div().flex().flex_wrap().gap_2().children(
                        ed.addable.iter().enumerate().map(|(i, (_, label))| {
                            pill(("tag-add", i), *label, false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.add_tag(i);
                                    cx.notify();
                                },
                            ))
                        }),
                    ))
            })
            .when(ed.hidden > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(match ed.hidden {
                            1 => "1 long tag, such as lyrics, isn't shown and won't change."
                                .to_string(),
                            n => format!(
                                "{n} long tags, such as lyrics, aren't shown and won't change."
                            ),
                        }),
                )
            })
            .children(warning)
            .into_any_element()
    }

    /// The cover with its buttons, and optionally fields beside it.
    fn render_cover_row(&self, ed: &TagEditor, beside: Option<Div>, cx: &mut Context<Self>) -> Div {
        let shown = match ed.new_art {
            ArtEdit::Keep => ed.cover.clone(),
            ArtEdit::Set(_) => ed.new_cover.clone(),
            ArtEdit::Remove => None,
        };
        let has_cover = shown.is_some();
        let centered = ed.album_only || beside.is_none();
        let side = match (beside.is_some() || !FULL_PAGE, ed.album_only) {
            (true, _) => scaled(COVER_SIZE),
            (false, false) => scaled(COVER_ABOVE),
            // There's nothing else on the page.
            (false, true) => {
                let around = scaled(200.);
                let room = (self.window_width - scaled(32.)).min(self.window_height - around);
                room.clamp(scaled(120.), scaled(440.)).floor()
            }
        };
        let tile = div()
            .id("tag-cover")
            .size(px(side))
            .flex_none()
            .rounded(px(CORNER))
            .overflow_hidden()
            .cursor_pointer()
            .map(|d| match shown {
                Some(cover) => d.child(
                    art(cover)
                        .size_full()
                        .rounded(px(CORNER))
                        .object_fit(ObjectFit::Cover),
                ),
                None => d
                    .bg(rgb(TRACK_BG))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Music, scaled(56.), DIM)),
            })
            .on_click(cx.listener(|this, _, _, cx| this.prompt_cover(cx)));

        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when(centered, gpui::Styled::justify_center)
            .child(
                pill("tag-cover-choose", "Choose cover…", false)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_cover(cx))),
            )
            .when(ed.art_changed(), |d| {
                d.child(pill("tag-cover-undo", "Undo", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(ed) = this.tag_editor.as_mut().filter(|ed| !ed.saving()) {
                            ed.new_art = ArtEdit::Keep;
                            ed.new_cover = None;
                            ed.edited();
                            cx.notify();
                        }
                    },
                )))
            })
            .when(has_cover, |d| {
                d.child(
                    pill("tag-cover-remove", "Remove", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(ed) = this.tag_editor.as_mut().filter(|ed| !ed.saving()) {
                                ed.new_art = ArtEdit::Remove;
                                ed.new_cover = None;
                                ed.edited();
                                cx.notify();
                            }
                        },
                    )),
                )
            });

        let songs = ed.album.len();
        if ed.album_only {
            let count = format!("For {}", format_count(songs, "song"));
            controls = controls.child(div().text_xs().text_color(rgb(MUTED)).child(count));
        } else if songs > 1 {
            let scope =
                |id: &'static str, label: &'static str, album: bool, cx: &mut Context<Self>| {
                    pill(id, label, ed.whole_album == album).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(ed) = this.tag_editor.as_mut().filter(|ed| !ed.saving()) {
                                ed.whole_album = album;
                                cx.notify();
                            }
                        },
                    ))
                };
            // One group, so a narrow window moves it down whole.
            controls = controls.child(
                div()
                    .map(|d| {
                        if centered {
                            d.w_full().justify_center()
                        } else {
                            d.ml_auto()
                        }
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .whitespace_nowrap()
                            .text_color(rgb(MUTED))
                            .child("Use cover for"),
                    )
                    .child(scope("tag-cover-song", "This song", false, cx))
                    .child(scope("tag-cover-album", "Whole album", true, cx)),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(centered, gpui::Styled::items_center)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(tile)
                    .children(beside.map(|fields| fields.flex_1().min_w_0())),
            )
            .child(controls)
    }

    fn render_tag_box(&self, ed: &TagEditor, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let field = &ed.boxes[ix];
        let focused = self.active_input == Some(ActiveInput::Tag(ix));
        let accent = palette().accent;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(if field.changed() { accent } else { MUTED }))
                    .child(field.label.clone()),
            )
            .child(
                div()
                    .id(("tag-box", ix))
                    .px_2p5()
                    .rounded(px(CORNER))
                    .bg(rgb(if FULL_PAGE { PANEL } else { BG }))
                    .border_1()
                    .border_color(Hsla::from(rgb(if focused { accent } else { TRACK_BG })))
                    .text_sm()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.tag_mouse_down(ix, ev, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(name_field(
                        &field.edit,
                        field.layout.clone(),
                        accent,
                        scaled(if FULL_PAGE { 40. } else { 34. }),
                        focused,
                    )),
            )
            .into_any_element()
    }
}
