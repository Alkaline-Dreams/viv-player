<p align="center">
  <img src="assets/viv-icon.svg" width="128" alt="V.IV Player icon">
</p>

<h1 align="center">V.IV Player</h1>

<p align="center">
  A music player for Windows and Android, written in Rust with
  <a href="https://www.gpui.rs">GPUI</a> and
  <a href="https://github.com/RustAudio/rodio">rodio</a>.
</p>

<p align="center">
  <a href="https://github.com/Alkaline-Dreams/viv-player/releases/latest">
    <img src="https://img.shields.io/github/v/release/Alkaline-Dreams/viv-player?label=Download%20the%20latest%20release&style=for-the-badge&color=5b8cff" alt="Download the latest release">
  </a>
</p>

![Playlist page](docs/screenshots/playlist.png)

## Features

- Library of the folders you choose, kept up to date as files change
- Songs, albums, artists, favorites and search
- Playlists with custom covers, and importing and exporting them as M3U files
- Play history, with recently played, most played and forgotten favorites
- Listening stats by week, month and year
- Queue with shuffle, repeat, play next and drag to reorder
- Gapless playback and crossfade
- Volume leveling between songs
- Synced lyrics from `.lrc` files or tags, with per-song timing
- Lyrics that light up as they're sung, word by word if they're timed that way
- Missing lyrics found on [LRCLIB](https://lrclib.net), if you turn it on
- Full-screen lyrics view
- Eight GPU-drawn backgrounds colored from the album cover
- Tag and cover art editing
- Your own pictures for artists
- Media keys, and the media controls of Windows and Android
- On phones: swipe the cover to skip, a song to queue it or add it to a playlist,
  and turn the full-screen player sideways for the cover beside the lyrics
- MP3, FLAC, AAC, ALAC, Ogg Vorbis and WAV

## Screenshots

| | |
| --- | --- |
| ![Songs](docs/screenshots/songs.png) | ![Album](docs/screenshots/album.png) |
| ![Waves background](docs/screenshots/lyrics-waves.png) | ![Bloom background](docs/screenshots/lyrics-bloom.png) |

![Full screen](docs/screenshots/full-screen.png)

Album: *Polygondwanaland* by King Gizzard & The Lizard Wizard, released free
for anyone to use.

## Using it

### Windows

Unzip it anywhere and run `V.IV Player.exe`. Nothing needs installing.
Requires 64-bit Windows 10 or 11.

Settings, the library, the queue and the play history are saved in
`%APPDATA%\V.IV Player\`, with a backup copy of the settings and library in case
a file gets damaged.

### Android

Open the `.apk` on the phone and let Android install it. Requires Android 8 or
newer on a 64-bit ARM phone, which is nearly all of them.

It starts with the phone's Music folder; Settings can add others. It asks for
access to all files, because Android has no smaller permission that includes
lyrics files next to songs and saving tags. Without it, music still plays.

If the phone backs up its apps, Android includes the player's settings, library
and history, but not the music.

### Playing

A song counts as played once you've heard half of it, or four minutes. The
player sends the history nowhere; Settings can clear it or turn it off.

Lyrics come from the song's tags, or from a `.lrc` or `.txt` file with the
same name in the same folder. For songs with none, or only unsynced ones, "Find
online" on the lyrics page lists what LRCLIB has to pick from. A setting does it
for every song you play: "Exact match" takes only those that surely are the
song's, and "First result" also less certain ones. Either replaces unsynced
lyrics if there are synced ones. Pick the last line of the list to keep a song
as it is. What's found is kept in the player's own folder, not next to your
music.
It's off by default. A lookup sends the song's title, artist, album and length,
and the player's name and version. The player sends nothing else.

### Keys

| Key | Action |
| --- | --- |
| Space | Play / pause |
| Left / Right | Previous / next song |
| Shift+Left / Shift+Right | Back / forward 5 seconds |
| Up / Down | Volume |
| M | Mute |
| F | Favorite the current song |
| I | Song info |
| Ctrl+A | Select all |
| Ctrl+F or / | Search |
| Q | Queue |
| L | Lyrics |
| B | Next background |
| F11 | Full screen |
| S / R | Shuffle / repeat |
| Alt+Left / Alt+Right | Back / forward between pages |
| Ctrl+, | Settings |
| Escape | Leave full screen, clear search, close a menu or deselect |
| Ctrl+Q | Quit |

## Building

Needs [Rust](https://rustup.rs) with the MSVC toolchain on Windows.

GPUI comes from [gpui-viv](https://github.com/Alkaline-Dreams/gpui-viv), a fork
of version 0.3.0 that lets apps draw with their own shaders on Windows and
Android, and scrolls more smoothly by touch. Cargo downloads it for you.

```powershell
cargo run --release
```

To build the portable zip in `dist\` (slower, fully optimized):

```powershell
powershell -ExecutionPolicy Bypass -File package.ps1
```

### Android

Also needs the [Android SDK](https://developer.android.com/studio) with its NDK,
Java 17 or newer, and [cargo-ndk](https://github.com/bbqsrc/cargo-ndk).
[gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) runs GPUI there.

```powershell
powershell -ExecutionPolicy Bypass -File build-android.ps1 -Release
```

It's signed with Android's test key, unless you make one of your own with
`new-signing-key.ps1` first. A phone takes updates only if they're signed with
the same key as the player it has.

### Checks

```powershell
cargo fmt --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

## Code layout

| Path | Contents |
| --- | --- |
| `src/main.rs` | Window setup and key bindings |
| `src/app/` | Player state: playback, queue, playlists, library scanning |
| `src/ui/` | Pages, dialogs and controls |
| `src/audio/` | Output, gapless playback, crossfade, loudness, waveform, media keys |
| `src/lyrics/` | Lyrics parsing and timing, and the background shaders (`*.hlsl`) |
| `src/tags/` | Reading and writing tags and covers |
| `src/history/` | Play history and stats, in an SQLite database |
| `src/library.rs`, `src/settings.rs` | Library and settings |
| `src/storage.rs` | Safe saving and recovery of damaged files |
| `src/web.rs` | Web requests, for finding lyrics |
| `src/android/`, `android/` | What only the Android app has, and its project |
| `assets/` | App icon, interface icons and sounds |

## License

MIT. See [LICENSE](LICENSE).

Third-party libraries keep their own licenses; see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
