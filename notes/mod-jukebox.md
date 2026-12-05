# Jukebox ownership

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`Application/Jukebox/` owns playback across menus and maps. `Radio` owns preferences,
metadata, and source transitions; `RadioPlayback` owns send cadence and reconnect
deduplication. Pending selections send immediately; idle frames do not resolve paths.
A saved station waits for the first catalog before sending playback commands.
Connection snapshots send the catalog before audio state so restoring a selection
cannot erase the report for a stream that kept playing across game restarts.
Clients without a native audio decoder set `Radio.LocalPlaybackSupported` before
workspace startup. OST source/transport actions are unavailable there, and the default
OST state observes host playback without sending a stop. Selecting a supported daemon
source activates normal transport policy, including explicit pause/stop.
`BrowserPlatform` installs one `IBrowserJukebox` before the first workspace frame.
Native clients leave that adapter unset. Each browser keeps its output and local preferences. Startup on local output can
request the OST independently of daemon state, subject to browser permission.
On server output the UI observes shared selection and volume until an explicit
action. Output changes always retire local playback. An orderly exit sends a
server stop only for a selected server output with stop-on-exit enabled.
`Sim/Jukebox/` adapts map presence and native music. `UI/Jukebox/` owns menus/actions
and notice presentation, connected once by Bootstrap. Recognition policy stays in
application; bounded child execution belongs to `Platform/Processes/`.

Spotify callbacks belong to the source revision and open terminals only after
session refresh. Native shutdown applies stop-on-exit and mute policy before closing the
socket: either setting requests a stop; otherwise playback may continue. Later
frames cannot send playback updates after shutdown begins. After a native OST handoff,
a shared player starting elsewhere suspends native music until the shared player goes idle.

Daemon `music/` validates selections before changing players and retains one transition
guard through reply. The ncspot guard spans IPC polling and applied-volume persistence,
preventing stop/reopen from reusing its socket mid-poll. `application/music_operations.rs`
adapts host-terminal launch/stop; session retains lifecycle guards. Recovery runs
after adoption. Tmux markers identify managed players and preserve applied volume.
The transition guard owns the resumable source and gain. The publication timer advances
a bundled track after its committed mixer input drains. Pausing releases playback and
keeps the selection available to the next client. Snapshot reads never apply ncspot gain.

Nothing bundles music any more (`mod/Sounds` and `Songs.xml` were deleted on 2026-12-05):
its catalog lists a built-in `ost` station whose stream is the book-hosted
`docs/src/ost/ost.m3u` (republish the book after changing the tracks). Any m3u stream
is a playlist: the shared player walks it in order; relay listeners open one entry per
request (`entry`), because browsers differ on chained Ogg.

Settings → Audio stores shared radio and OST routing in `daemon.audio_output`: a backend
preference and an optional host PCM ID. Empty device follows server/default routing.
The output catalog is read-only and endpoint-local; physical sound-server sink routing
remains with the desktop. These settings do not control native OST or ncspot.
Saving retires the current radio output and reconnects the requested stream; stale
openers cannot restore the previous device. Auto prefers the buffered Pulse PCM, then the system default. Direct PipeWire
is excluded from the catalog and opening policy, including saved device IDs.
The old `pipewire` backend value deserializes as `pulse`; PipeWire desktops use
their Pulse-compatible server.
An explicit PCM is tried first, then the backend preference and system default.

Daemon audio tries preferred ALSA devices then default, excluding null sinks and
repeated IDs. Backend failure retires the device, excludes its PCM from recovery attempts,
and restarts the source after bounded backoff. Recovery publishes no terminal
error, so the mod retains the station; exhausted retries publish the failure.
A new source generation or routing change clears failed-device exclusions.
Stop/replacement cancels delayed recovery. Reopening restarts files/reconnects stations. The audio worker owns one idle/opening/playing/backoff source phase; each live
run carries its source, generation, and cancellation together. Output-device lifetime and
recovery budget remain separate. Control owns request identity and narrow playback/title
publication operations, registering cancellation before the worker starts an opener.
CPAL handles ordinary underruns. Audio handoff uses preallocated atomic sample
blocks: steady-state callbacks must not allocate, free, lock, or wake the feeder.
Output opening requests the decoded source rate and channel count before falling back
to the device default. Matching source formats reuse the output; a format change
retires it before reopening, with buffer frames recalculated for the requested rate.
The opener owns the output during this handoff; stale completions cannot publish it.
Source and negotiated output formats are logged so fallback conversion is visible.
Each fixed-format run gets a separate mixer input, so converter buffers are created
on the worker rather than rebuilt at callback span boundaries.
The worker logs aggregated output underruns and source starvation separately.
CPAL requests real-time scheduling for its output callback through
RealtimeKit over the system D-Bus; unavailable or denied promotion logs a failure
and playback continues with normal scheduling. Feeders and Tokio workers stay normal.
Each player has its own generation shared
by feeders, title sinks, and reconnects; one player cannot retire another's work.

Station network idle timeouts apply per input wait. Live responses have no overall
deadline: continuous traffic or playback backpressure must not force reconnects.
Catalog reload failure retains the valid snapshot for retry. Mutation errors distinguish
saved disk changes from failed activation so repaired definitions can activate later.

Native OST playback used the bundled SongDefs (deleted). Switching from a daemon source to
native OST waits for the current stop-token acknowledgement. Selection changes and
disconnects revoke the acknowledgement. Browser local playback has no shared
handoff. Its media element plays authored OST or encoded station audio from the
same-origin host. The host authenticates to slopd. Listener metadata and the
upstream request belong to that playback attempt, independently of the shared
audio worker. Pausing live radio releases the request.

The first local song on a profile's first run is `pace`. Native playback advances
without the vanilla random inter-track delay. Previous/next follow bundled SongDef
order; shuffle selects another track. Shared navigation carries the caller’s hidden source IDs. Radio navigation follows visible catalog order,
wraps, and selects the closest bitrate (lower on ties). Pause stops playback and
retains the source; play restarts it. Spotify track navigation stays in ncspot.
The dropdown uses Unicode media symbols with text presentation for transport
actions, preceded by a disabled current-track row while playback has a track label.
The map component owns the jukebox reference, including cargo in its separate
opening pod. It saves that reference so player reconciliation cannot replace
pending cargo, including after loading during arrival. Player delivery is independent
of agents; reconciliation repairs a missing or destroyed jukebox after the player lands.
Pausing daemon streams/Spotify stops them to avoid background playback/downloads.
Spotify requires ncspot and host audio output. Native RimWorld falls back to OST
for unavailable saved selections. A browser keeps its selected output when the
daemon reports it unavailable.

Station storage/API edits belong to the daemon; track identity to
[likes and recognition](mod-jukebox-library.md). See [sources](daemon-files.md),
[stores](daemon-config-stores.md), and [client transport](mod-client.md).
User setup belongs to the [Jukebox guide](../docs/src/customization/jukebox.md).

## Web client: Spotify on this device

`music::librespot` runs librespot in a marked host terminal (`@slopworld_librespot`),
adopted after a daemon restart like ncspot. The terminal only serves the one-time
OAuth sign-in (`--oauth-port 0` makes librespot ask for the redirect URL on stdin) and
its log; Spotify apps control playback through Connect. Its output is
`--backend pipe --passthrough` into a FIFO in `$XDG_RUNTIME_DIR/slopworld-librespot`:
Spotify's Ogg Vorbis pages, never decoded. `audio::spotify` reads them. librespot
does not pace passthrough at all (no sound device blocks it), so the reader holds
itself to playback speed from granule positions, a few seconds ahead. Otherwise
librespot would race through tracks.

Each track, and each seek, is a new Ogg logical stream. The feed keeps the current
and previous track and serves one per response (`/media/spotify`). A browser's `follow`
identity gets the track after the one it was last served; a new listener joins the
current track a few seconds behind its newest page, with the header pages first.
`--onevent` writes track details for the title poll. The trap: the reader opens the
FIFO read-write, because librespot closes its sink on pause and a read-only FIFO would
then report end of file.

