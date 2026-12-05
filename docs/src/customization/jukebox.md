# Jukebox

Open the map jukebox or status-bar jukebox control. The OST is a built-in source;
**Settings > Audio > Sources** controls its visibility.

Native RimWorld always plays the bundled OST locally. The daemon plays radio and Spotify.
Switching back to OST waits for the daemon to stop, so the two players do not overlap.

In slopweb, open **Jukebox → Output** to choose where you hear music.

- **This device** (default) plays the OST or a radio station in your browser.
  Each listener can choose a different source and volume. If the browser asks for
  interaction before playing, click or press a key. Pausing radio disconnects the
  stream. Playing again joins the live broadcast.
- **Server** plays through the named daemon host. Everyone controlling that server
  sees the same selection and volume. Pause keeps the selection so any client can
  resume it. The latest command controls playback. If shared controls ask for a
  daemon update, update `slopd` or choose **This device** for local playback.

Local playback starts paused, and the browser downloads no music until you press
Play. The browser remembers your output and whether you left local playback
playing. Switching outputs stops local sound and leaves
the server player alone. On returning to **This device**, press Play to hear your
local selection again. With **Server** selected, **Stop shared player on exit** stops shared
playback when you close the workspace normally, even if another device last changed
the music.

Playback controls act on tracks for OST and on stations for radio. Switching radio
stations preserves the closest available bitrate. Pausing stops playback; playing
restarts the selected source. Spotify track selection stays in its terminal.

For daemon audio playback, install `rtkit` on the machine running the daemon
and make its system D-Bus available so the daemon
can request real-time scheduling for its audio output thread. Playback continues
without that priority if the request fails; the daemon journal records the failure.

## Internet radio

<img src="../images/jukebox-menu.jpg" alt="Jukebox menu with playback controls and radio sources" align="right" width="280">

Add a radio station with **Settings > Audio > Add source**. Edit or remove sources
in the Sources table. ICY metadata supplies the track display. Volume multiplies
RimWorld's audio settings; pausing a station releases its stream at the selected output.

For song recognition, install `songrec` on the game machine; it uses local audio output,
with `pactl` selecting the default output monitor.
Open **Jukebox → History** to see your liked tracks. In slopweb, likes survive
reloads and are shared by tabs using the same browser profile and origin, for both
**This device** and **Server** playback. **Edit file** opens the liked tracks as TOML.
In native RimWorld it opens the local file in your system editor.
See [Paths and files](../reference/paths.md) for native file locations.

## Spotify via ncspot

This feature requires Spotify Premium and `ncspot` installed on the machine
running the daemon, with audio output available there. Sidecar mode does not
support Spotify playback. In slopweb the menu explains when Spotify is unavailable. In native RimWorld the
source is hidden when ncspot is unavailable.

1. Install `ncspot`.
2. Choose **Tune → Spotify (ncspot)**.
3. Complete ncspot's login.
4. Choose music in its terminal.

In slopweb, choosing Spotify selects **Server** and opens its player. Switching output back to **This device** leaves Spotify playing on the server. Pausing the server or choosing OST/radio on the server closes `ncspot`. Playing starts it again. Use its
terminal to resume or choose music. **Stop on exit** also applies. Playback and
Spotify library controls remain in `ncspot`. "Like" button writes only SlopWorld's local likes.

## Spotify on this device via librespot

The web client can play Spotify on the device you are using. It needs Spotify Premium
and `librespot` installed on the daemon host. The audio is Spotify's own Ogg Vorbis
stream, passed through the daemon unchanged. It is not decoded and re-encoded on the
way, so the only lossy step is Spotify's.

1. Install `librespot` on the daemon host.
2. With output set to **This device**, choose **Tune → Spotify (librespot)**.
3. The first time, its terminal opens. Open the link it prints, sign in, then paste the
   address your browser lands on (it fails to load; that is expected) into the terminal.
   librespot remembers the sign-in.
4. In any Spotify app, choose the device **SlopWorld (*host*)** and play something.

Spotify apps choose what plays: Previous, Next and Shuffle are theirs. Pause stops this
device's playback only. The browser trails the Spotify app by a few seconds. **Open
Spotify device** shows librespot's terminal again. Firefox and Chromium-based browsers
play the stream; Safari cannot decode Ogg Vorbis.

## Song recognition

**Recognize** identifies the song a radio station plays. The daemon records a short clip
from the station and sends it to `songrec`, so `songrec` must be installed on the daemon
host. Recognition works for both outputs. It is not offered for the OST, which already
names its songs, or for Spotify.

## Sidecar limitations

Native RimWorld plays the bundled OST in sidecar mode. In slopweb, **This device** also plays browser-supported radio streams through the sidecar. The sidecar needs no speakers for this. Shared audio output, song recognition, and Spotify are unavailable in sidecar mode.

## Radio output

In **Settings → Audio**, use **Server audio device** in slopweb or **Radio output** in
native RimWorld to choose where the daemon plays shared OST and radio. Leave
Output and Backend on **Auto** for normal use. Auto prefers buffered PulseAudio-compatible output. Auto shows the detected output in parentheses. The list contains outputs exposed by the daemon host's audio system.
With a sound-server output, use desktop sound settings to choose speakers or
headphones. **Refresh outputs** updates the list and shows the currently open output.

The advanced backend preference can favor PulseAudio-compatible output (including
PipeWire's Pulse server) or the system default. Direct PipeWire output is not offered. If a selected output
cannot open, the daemon falls back automatically. **Save** persists the choice on
the daemon host and reconnects any playing radio stream; **Discard** restores the
saved settings. These choices do not route RimWorld's OST/game sounds or Spotify.
