# Jukebox

Open the status-bar jukebox control. The OST is a built-in source streamed from
<https://slopworld.space/ost/ost.m3u>; no package bundles it. **Settings > Audio >
Sources** controls its visibility.

In a browser, open **Jukebox → Output** to choose where you hear music. **Settings >
Audio > Playback location** offers the same choice as **This browser** and **Daemon host**.
The desktop app always uses the server output.

- **Server (shared)**, the default, plays through the daemon host. Everyone controlling
  that server sees the same selection and volume. Pause keeps the selection so any client
  can resume it. The latest command controls playback.
- **This device** plays the OST or a radio station in your browser. Each listener can
  choose a different source and volume. If the browser asks for interaction before
  playing, click or press a key. If the stream drops, the browser reconnects to it a few
  times before showing an error.

Local playback starts paused, and the browser downloads no music until you press
Play. The browser remembers your output. Switching outputs stops local sound and leaves
the server player alone; on returning to **This device**, press Play to hear your
local selection again. The server player keeps playing when you close the workspace. The
desktop app remembers whether the server player was playing: if it finds the player
stopped when it connects again, after a reload, a restart or a daemon restart, it starts
playback again.

Previous and Next step through tracks for the OST and stations for radio. Switching radio
stations preserves the closest available bitrate. Pausing radio releases its stream at
the selected output; playing again joins the live broadcast.

For server playback, install `rtkit` on the daemon host and make its system D-Bus
available so the daemon can request real-time scheduling for its audio output thread.
Playback continues without that priority if the request fails.

In [sidecar mode](../installation/sidecar.md), **This device** plays the OST and
browser-supported radio streams, and the sidecar needs no speakers for this. Server
output, song recognition, and Spotify are unavailable there.

## Internet radio

Add a radio station with **Settings > Audio > Add station**. Edit or remove stations
in the **Sources** group. ICY metadata supplies the track display.

The daemon follows a station's redirects and playlist entries only to public internet
addresses. To play a station on your own machine or network, give its URL with an IP
address (`http://192.168.1.20:8000/stream`), `localhost`, a single-word host name
(`http://nas:8000/`), or a `.local`, `.lan`, `.home.arpa` or `.internal` name.

Open **Jukebox → History** to see your liked tracks. The daemon stores likes in
`<DATA>/jukebox.toml`, so every client of that daemon shares them, for both outputs.
**Edit file** opens the liked tracks as TOML.

## Spotify via ncspot

This requires Spotify Premium and `ncspot` on the daemon host, with audio output
available there. The menu explains when Spotify is unavailable.

1. Install `ncspot`.
2. Choose **Tune → Spotify (ncspot)**.
3. Complete ncspot's login.
4. Choose music in its terminal.

Choosing Spotify selects **Server (shared)** and opens its player. Switching output back
to **This device** leaves Spotify playing on the server. Pausing the server or choosing
OST or radio on the server closes `ncspot`; playing starts it again, and you resume or
choose music in its terminal. Playback and Spotify library controls stay in `ncspot`.
The jukebox's like button writes only SlopWorld's likes.

## Spotify on this device via librespot

The browser can play Spotify on the device you are using. It needs Spotify Premium
and `librespot` on the daemon host. The daemon passes Spotify's Ogg Vorbis stream
through without re-encoding it.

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
from the station and passes it to `songrec`, which must be installed on the daemon
host. Recognition works for both outputs. It is not offered for the OST, which already
names its songs, or for Spotify.

## Radio output

In **Settings > Audio > Radio output**, **Server device** chooses where the daemon plays
shared OST and radio. Leave **Audio system** and **Server device** on **Auto** for normal
use; Auto prefers buffered PulseAudio-compatible output and shows the detected choice in
parentheses. The list contains outputs exposed by the daemon host's audio system. With
a sound-server output, choose speakers or headphones in the desktop sound settings.
**Refresh devices** updates the list and shows the currently open output.

**Audio system** can favor PulseAudio-compatible output (including PipeWire's Pulse
server) or the system default. Direct PipeWire output is not offered. If a selected output
cannot open, the daemon falls back automatically. **Save** persists the choice on
the daemon host and reconnects any playing radio stream. These choices do not route Spotify.

About 15 seconds after the server player stops, the daemon closes its output so the
sound server can suspend it and other applications can use an exclusive device. If an
OST playlist runs out of playable tracks, the server player stops with an error; press
Play to try again.
