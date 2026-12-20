# V.IV Player

A music player for Windows, built in Rust with [GPUI](https://www.gpui.rs).

## Features

- **Music Library** with watched folders and persistent tag caching (`library.json`) for instant startup
- Browse by **Songs** (sortable columns), **Albums** (cover grid + disc/tracklist detail), **Artists**, and **Favorites**
- **Instant multi-word search** across title, artist, album, and year (`Ctrl+F` or `/`)
- **User Playlists** (covers made from an icon and a color, from album art, or from your own image) & separate **Playback Queue** with live Favorites/Playlist queue sync, drag-and-drop reordering, auto-scroll, and right-click context menus
- Drag and drop folders or audio files straight from Windows Explorer
- The playing song is always first in the queue, and shuffle reorders the queue itself. Songs leave it once played, Previous puts it back how it was, and when it runs out it refills from the playlist, favorites or songs you started
- Shuffle, repeat all or one song, hover seek-time preview, clickable remaining-time readout, and scroll-wheel volume
- Keyboard and headset media keys, with the song and cover shown in Windows' media controls
- Synced lyrics (`.lrc` files or embedded `SYLT` / text tags) with a karaoke-style wipe; click any line to jump to it. The **Sync** button sets timing and wipe for one song. Songs without lyrics show their cover, title, artist and album there
- **Edit tags and cover art**: right-click a song to change any of its tags, add new ones, or set a cover for that song or its whole album. Changes are written to the music files; each is made on a copy and checked before it replaces the original
- Crossfade between songs, and even volume across loud and quiet ones
- Settings: watched library folders, remembered queue, lyrics timing and text size, accent color

## Using it

Unzip anywhere and run `V.IV Player.exe`. Nothing to install.
On first launch your Windows `Music` folder is indexed automatically; add or remove folders anytime from the sidebar, Settings, or by dragging them into the window.

| Key | Action |
| --- | --- |
| Space | Play / pause |
| Media keys | Play / pause, next, previous, stop (also in the background) |
| Left / Right | Previous / next track |
| Shift+Left / Shift+Right | Seek −5s / +5s |
| Up / Down | Volume |
| M | Mute / unmute |
| F | Favorite / unfavorite current track |
| I | Song info (codec, bitrate, sample rate, tags) |
| Ctrl+click | Select a song, or deselect it |
| Shift+click | Select every song from the last one clicked |
| Ctrl+A | Select the whole list |
| Ctrl+F or / | Search library |
| Q | Playback queue |
| L | Lyrics view |
| B | Next moving background, on the lyrics page or in full screen |
| F11 | Full-screen view with the cover, song and lyrics |
| S / R | Shuffle / repeat off, all or one song |
| Ctrl+, | Settings |
| Escape | Leave full screen / clear search / close menu / deselect songs |
| Ctrl+Q | Quit |

Lyrics are read from the file's tags, or from a `.lrc` / `.txt` file with the same name next to the song.

Settings, the library, the queue and your place in it are saved to `%APPDATA%\V.IV Player\`. Settings and the library keep a backup next to them, used if the file is ever damaged.

## Finding your way around the code

| Path | What's in it |
| --- | --- |
| `src/main.rs` | Opens the window and binds the keys |
| `src/app/` | `MusicPlayer` and what it can do: playback, queue, playlists, library scan |
| `src/ui/` | Everything drawn on screen, one file per page or dialog |
| `src/audio/` | Decoding and output, repeat, media keys |
| `src/lyrics/` | Parsing lyrics, per-song timing, and their animation |
| `src/tags/` | Reading tags and covers, and writing them back safely |
| `src/library.rs`, `src/settings.rs` | The library and the settings |
| `src/storage.rs` | Saving files safely and recovering damaged ones |
## Building

```powershell
cargo run --release
```

That build is quick to repeat after a change. To make the portable zip in `dist\`, which is fully optimized and takes longer:

```powershell
powershell -ExecutionPolicy Bypass -File package.ps1
```

The app icon is drawn in `assets/viv-icon.svg`; `assets/viv.ico` is rendered from it at 16–256 px.
