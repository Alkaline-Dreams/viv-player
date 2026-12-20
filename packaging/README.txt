V.IV Player
===========

A music player for Windows.

Run "V.IV Player.exe". Nothing needs installing. On first launch it adds
your Music folder; add or remove folders from the sidebar or Settings, or
drag them into the window.

Lyrics are read from the song's tags, or from a .lrc or .txt file with the
same name in the same folder.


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
  thumbs-192\     Small cover images

settings.json and library.json keep a backup copy next to them, used if
the file is ever damaged. To start fresh, close the player and delete the
folder.

Tag and cover edits are saved into the music files themselves.


License
-------

MIT. See LICENSE. Third-party licenses are in THIRD-PARTY-NOTICES.md.
