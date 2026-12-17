# V.IV Player

A music player for Windows, built in Rust with [GPUI](https://www.gpui.rs).

## Features

- Playlist with drag-and-drop reordering, auto-scroll and a right-click menu
- Shuffle and repeat (all / one)
- Album art, title and artist from tags, with cover thumbnails in the playlist
- Synced lyrics (.lrc files or embedded in tags) with a karaoke-style wipe;
  click a line to jump to it
- Settings: remembered playlist, lyrics timing and text size, accent colours
- Smooth scrolling throughout

## Using it

Unzip anywhere and run `V.IV Player.exe`. Nothing to install.
Add songs with **Add files** / **Add folder**, or pass paths on the command line.

| Key | Action |
| --- | --- |
| Space | Play / pause |
| Left / Right | Previous / next track |
| Up / Down | Volume |
| L | Lyrics view |
| S / R | Shuffle / repeat |
| Ctrl+, | Settings |
| Ctrl+Q | Quit |

Lyrics are read from the file's tags, or from a `.lrc` / `.txt` file with the
same name next to the song.

Settings are saved to `%APPDATA%\V.IV Player\settings.json`.

## Building

```powershell
cargo run --release
```

To make the portable zip in `dist\`:

```powershell
powershell -ExecutionPolicy Bypass -File package.ps1
```

The app icon is drawn in `assets/viv-icon.svg`; `assets/viv.ico` is rendered
from it at 16–256 px.