# Third-party notices

V.IV Player is under the MIT License (see `LICENSE`). The libraries it uses
keep their own licenses, listed below. All of them allow the player to be
shared, changed and sold, as long as their notices are kept.

## Main libraries

| Library | What it does here | License |
| --- | --- | --- |
| [GPUI](https://github.com/zed-industries/gpui) (`gpui`, `gpui_platform`) | The window, layout, text and GPU drawing. [Changed](https://github.com/Alkaline-Dreams/gpui-viv) to also run the shaders of the lyrics and the moving backgrounds, and for smoother touch scrolling | Apache-2.0 |
| [gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) (Android) | Running GPUI on phones | Apache-2.0, chosen from GPL-3.0-or-later OR AGPL-3.0-or-later OR Apache-2.0 |
| [rodio](https://github.com/RustAudio/rodio) | Playing audio, mixing and the output device | MIT OR Apache-2.0 |
| [Symphonia](https://github.com/pdeljanov/Symphonia) (through rodio) | Decoding MP3, FLAC, AAC, ALAC, Ogg Vorbis and WAV | MPL-2.0 |
| [cpal](https://github.com/RustAudio/cpal) (through rodio) | Talking to the audio devices | Apache-2.0 |
| [Lofty](https://github.com/Serial-ATA/lofty-rs) | Reading and writing tags and cover art | MIT OR Apache-2.0 |
| [ebur128](https://github.com/sdroege/ebur128) | Measuring how loud songs are, to even out volume | MIT |
| [image](https://github.com/image-rs/image) | Decoding and resizing cover art and playlist images | MIT OR Apache-2.0 |
| [rusqlite](https://github.com/rusqlite/rusqlite) | Keeping the play history | MIT |
| [SQLite](https://www.sqlite.org) (through rusqlite) | The database it's kept in | Public domain |
| [windows-rs](https://github.com/microsoft/windows-rs) | Media keys, the Windows media controls, and compiling the shaders of the lyrics and the moving backgrounds | MIT OR Apache-2.0 |
| [serde](https://github.com/serde-rs/serde), [serde_json](https://github.com/serde-rs/json) | Saving settings and the library | MIT OR Apache-2.0 |
| [serde-saphyr](https://github.com/bourumir-wyngs/serde-saphyr) | Reading the word timings of lyrics from LRCLIB | MIT OR Apache-2.0 |
| [jni](https://github.com/jni-rs/jni-rs), [android-activity](https://github.com/rust-mobile/android-activity) (Android) | Talking to Android | MIT OR Apache-2.0 |
| [AndroidX](https://developer.android.com/jetpack/androidx) Core and Core SplashScreen (Android) | The splash screen and system bars | Apache-2.0 |
| [ureq](https://github.com/algesten/ureq), [rustls](https://github.com/rustls/rustls) (Android) | Secure web requests, for finding lyrics | MIT OR Apache-2.0; Apache-2.0 OR ISC OR MIT |
| [anyhow](https://github.com/dtolnay/anyhow) | Error messages | MIT OR Apache-2.0 |
| [raw-window-handle](https://github.com/rust-windowing/raw-window-handle) | Reaching the window for the media controls | MIT OR Apache-2.0 OR Zlib |
| [embed-resource](https://github.com/nabijaczleweli/rust-embed-resource) (build only) | Putting the icon into the `.exe` | MIT |

## Everything else

The rest of the roughly 360 crates in a Windows build, or 420 in an Android
one, are smaller dependencies of the libraries above. All of them are under
permissive licenses: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Zlib, ISC,
0BSD, CC0-1.0, BSL-1.0, Unlicense, CDLA-Permissive-2.0 or Unicode-3.0, mostly
offering a choice of several. Where the GPL is one of the choices, another one
is used. To list them all with their versions and licenses:

```powershell
cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc
```

For Android, it's `aarch64-linux-android`.

## About the MPL-2.0 (Symphonia)

The MPL-2.0 applies per file: it only asks that changes to Symphonia's own
files are shared under the MPL-2.0 too. V.IV Player uses Symphonia unchanged,
from crates.io, and its source is available at the link above, which meets
the license for this source code and the built `.exe` and `.apk`.

## Lyrics shader

Three short functions in `src/lyrics/wipe.hlsl` and `wipe.wgsl`, which make the letters look like
the rest of the text, are adapted from
[Windows Terminal](https://github.com/microsoft/terminal): Copyright (c) Microsoft
Corporation. MIT License.

## Icons

The icons in `assets/icons/` were drawn for this project in the outline style
of [Feather](https://github.com/feathericons/feather) (MIT) and
[Lucide](https://github.com/lucide-icons/lucide) (ISC). A few follow those
sets' shapes closely, so their notices are kept here:

- Feather: Copyright (c) 2013-2023 Cole Bemis. MIT License.
- Lucide: Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022
  as part of Feather (MIT). All other copyright (c) for Lucide are held by
  Lucide Contributors 2022. ISC License.

The app icon, `assets/viv-icon.svg` and `assets/viv.ico`, was made for this
project.
