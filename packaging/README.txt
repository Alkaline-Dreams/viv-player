V.IV Player
===========

A music player for Windows.

Run "V.IV Player.exe". Nothing needs installing. On first launch it adds
your Music folder; add or remove folders from the sidebar or Settings, or
drag them into the window.

Lyrics are read from the song's tags, or from a .lrc or .txt file with the
same name in the same folder. For songs with none, or only unsynced ones,
"Find online" on the lyrics page lists what lrclib.net has to pick from. A
setting does it for every song you play: "Exact match" takes only those
that surely are the song's, and "First result" also less certain ones.
Either replaces unsynced lyrics if there are synced ones. Pick the last
line of the list to keep a song as it is. It's off by default. A lookup
sends the song's title, artist, album and length, and the player's name
and version. Nothing else goes online.


Keys
----

Space                      Play / pause
Left / Right               Previous / next song
Shift+Left / Shift+Right   Back / forward 5 seconds
Up / Down                  Volume
M                          Mute
F                          Favorite the current song
I                          Song info
Ctrl+A                     Select all
Ctrl+F or /                Search
Q                          Queue
L                          Lyrics
B                          Next background
F11                        Full screen
S / R                      Shuffle / repeat
Alt+Left / Alt+Right       Back / forward between pages
Ctrl+,                     Settings
Escape                     Leave full screen, clear search, close a menu
                           or deselect
Ctrl+Q                     Quit

Ctrl+click selects one song at a time, Shift+click selects a range.
Media keys work while the player is in the background.


Where things are stored
-----------------------

%APPDATA%\V.IV Player\

  settings.json   Settings
  library.json    Music folders, playlists, favorites and saved tags
  queue.json      The queue
  position.json   The playing song and where you were in it
  history.db      What you've played, and when
  thumbs-320\     Small cover images
  lyrics\         Lyrics found online

A song counts as played once you've heard half of it, or four minutes. The
history never leaves your computer. Settings can clear it or turn it off.

settings.json and library.json keep a backup copy next to them, used if
the file is ever damaged. To start fresh, close the player and delete the
folder.

Tag and cover edits are saved into the music files themselves.


License
-------

MIT. See LICENSE. Third-party licenses are in THIRD-PARTY-NOTICES.md.
