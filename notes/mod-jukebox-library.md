# Jukebox likes and recognition

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`Radio` owns track identity and captures like records; `JukeboxActions` owns the
handoff to `JukeboxLibrary` and player notifications. Likes preserve original station
metadata separately from effective recognized/formatted artist and title.
OST likes use one native-track snapshot for confirmation and persistence rather
than daemon metadata or saved radio selection.
`JukeboxLikeWriter` owns the TOML record format and native file append for both
playback modes; native snapshots require usable artist, title, and source values,
while `Radio` owns daemon metadata eligibility.

Recognition applies to active unmuted daemon playback, excluding Spotify, even when
raw metadata is absent. One lookup is active at a time, with cancellation/timeout.
Late results cannot cross source or track changes or overwrite raw station metadata.

Native history and likes share one game-local file, including in sidecar mode.
Edit file opens that path through the game host's file association.
In slopweb, Like, History and the TOML editor share one document in origin storage.
The browser serializes mutations across tabs with a Web Lock. Editor saves compare
the opened text under that lock, and open history views reload on storage changes.
File locations belong to [paths](../docs/src/reference/paths.md), playback
modes to [jukebox](mod-jukebox.md), and user workflow to the [Jukebox guide](../docs/src/customization/jukebox.md).
OST export and installation tooling own filenames and SongDef updates. Native track
snapshots display the artist as `terry fail` and omit file extensions and trailing
export dates from titles; likes use that same normalized identity.

## Web client

The web client keeps likes on the daemon, in the same `jukebox.toml` under the data
root that the native mod appended to (`slopd/src/jukebox_likes.rs`, routes
`/api/jukebox/likes`). The daemon only appends, reads and replaces the document;
`JukeboxService` captures what a like records. Editor saves send the text they
opened, and the daemon refuses with 409 if the file changed meanwhile. Likes an
older web build kept in browser storage are imported once on connect.

Recognition runs on the daemon (`slopd/src/audio/recognize.rs`): it records about
14 s from a fresh connection to the station (so Ogg streams start with their
headers) and runs `songrec audio-file-to-recognized-song`. It never listens to a
sound device, so it works for both outputs. The request stays open while it runs;
cancelling closes it, which drops the recording and kills songrec. The client
still owns eligibility (playing, not Spotify, not a playlist like the OST) and
drops a result whose track changed. `Capabilities.songrec` gates the row.
