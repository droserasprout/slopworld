# Jukebox

The **♫** button in the top bar opens the jukebox. Its built-in OST streams from
<https://slopworld.space/ost/ost.m3u>; hide it in **Settings > Audio > Sources**.

## Output

Browsers pick an output in **Jukebox → Output** (or **Settings > Audio > Playback location**);
the desktop app always uses the server.

- **Server (shared)**, the default, plays on the daemon host. Clients share its source and
  volume; the latest command wins. It outlives the workspace, and the desktop app restarts
  it if it finds it stopped.
- **This device** plays in your browser with your own source and volume. It starts paused and
  downloads nothing until Play. Dropped streams are retried a few times.

Switching output stops local sound and leaves the server alone. Switching stations keeps the
closest bitrate. Pausing radio releases the stream; Play rejoins the live broadcast.

Server playback requests real-time priority through `rtkit` on the system D-Bus, if present.
In [sidecar mode](../installation/sidecar.md) only **This device** works: no server output,
song recognition or Spotify.

## Internet radio

Add stations in **Settings > Audio > Add station**; edit them under **Sources**.

The daemon follows redirects and playlist entries only to public addresses. For a station
on your network, use an IP address (`http://192.168.1.20:8000/stream`), `localhost`, a
single-word host (`http://nas:8000/`), or a `.local`, `.lan`, `.home.arpa` or `.internal` name.

**Jukebox → History** lists liked tracks, kept in `<DATA>/jukebox.toml` for all clients.
**Edit file** opens it.

## Spotify via ncspot

Needs Spotify Premium, and `ncspot` and audio output on the daemon host.

1. Choose **Tune → Spotify (ncspot)**. This switches to **Server (shared)**.
2. Log in to ncspot and pick music in its terminal.

Pausing the server or tuning it elsewhere closes `ncspot`; Play restarts it. Control playback
in `ncspot`; the like button writes SlopWorld likes only.

## Spotify on this device via librespot

Needs Spotify Premium and `librespot` on the daemon host. The daemon relays Spotify's Ogg
Vorbis stream unchanged, so Safari cannot play it; Firefox and Chromium can.

1. With output on **This device**, choose **Tune → Spotify (librespot)**.
2. The first time, its terminal opens. Open the printed link, sign in, and paste the address
   your browser lands on (it fails to load, as expected) into the terminal. The sign-in is kept.
3. In any Spotify app, pick the device **SlopWorld (*host*)** and play.

The Spotify app owns Previous, Next and Shuffle; Pause stops this device only. Playback lags a
few seconds. **Open Spotify device** reopens librespot's terminal.

## Song recognition

**Recognize** identifies the playing radio song with `songrec` on the daemon host, for either output.

## Radio output

**Settings > Audio > Radio output** sets where the daemon plays shared OST and radio (not
Spotify). **Auto** for **Audio system** and **Server device** prefers PulseAudio-compatible
output (PipeWire's Pulse server included); the alternative is the system default, not direct
PipeWire. With a sound server, pick speakers in the desktop sound settings. **Save** reconnects
a playing stream; an output that fails to open falls back automatically.

The daemon releases its output 15 seconds after the player stops. If the OST runs out of
playable tracks, the player stops with an error; press Play to retry.
