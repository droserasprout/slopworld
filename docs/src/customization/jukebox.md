# Jukebox

The **♫** button in the top bar opens the jukebox. It comes with SlopWorld's own soundtrack,
which streams from <https://slopworld.space/ost/ost.m3u>, and plays internet radio and
Spotify. To hide the soundtrack, go to **Settings > Audio > Sources**.

## Output

In a browser, **Jukebox → Output** decides where the sound comes from:

- **Server (shared)** is the default. The daemon's machine plays, and every client controls
  the same player. It keeps playing when you close the client.
- **This device** plays in your browser, with its own station and volume. It starts paused
  and downloads nothing until you press Play.

Switching to the server stops the sound in the browser, but switching away does not stop the
server. The desktop app always uses the server. In [sidecar
mode](../installation/sidecar.md) only **This device** works, without Spotify and song
recognition.

## Internet radio

There are no stations at first ([why](../getting-started/faq.md)). Add them under
**Settings > Audio > Add station**.

Pausing disconnects from the station, and Play joins the live broadcast again.

A station in your own network needs an address that looks local: an IP address such as
`http://192.168.1.20:8000/stream`, `localhost`, a single word such as `http://nas:8000/`, or
a name ending in `.local`, `.lan`, `.home.arpa` or `.internal`. The daemon does not follow
links from public stations into your network.

**Jukebox → History** lists the tracks you liked, for all clients. **Edit file** opens the
list, which is stored in `<DATA>/jukebox.toml`.

### Song recognition

**Recognize** names the song that is playing on the radio. It needs `songrec` on the
daemon's machine and works with both outputs.

## Spotify

Both ways need Spotify Premium.

### On the server, with ncspot {#spotify-via-ncspot}

Install `ncspot` on the daemon's machine, which must have audio output.

1. Choose **Tune → Spotify (ncspot)**. The output switches to **Server (shared)**.
2. Log in and pick music in the terminal that opens.

You control the music in ncspot. Pausing the jukebox or tuning to something else closes
ncspot, and Play starts it again. The like button saves to SlopWorld's own list, not to
Spotify.

### On this device, with librespot {#spotify-on-this-device-via-librespot}

Install `librespot` on the daemon's machine. This works in Firefox and Chromium but not in
Safari, which cannot play Spotify's Ogg Vorbis stream.

1. Set the output to **This device** and choose **Tune → Spotify (librespot)**.
2. The first time, a terminal opens. Open the link it prints and sign in. Your browser then
   lands on a page that fails to load, which is expected. Copy that page's address into the
   terminal.
3. In any Spotify app, pick the device **SlopWorld (*host*)** and play.

Use the Spotify app to change tracks. Pause in the jukebox stops only this device. Playback
is a few seconds behind. **Open Spotify device** shows the terminal again.

## Radio output

**Settings > Audio > Radio output** picks the server's sound system and device for the
soundtrack and radio. **Auto** prefers PulseAudio or PipeWire, and you then pick speakers in
your desktop's sound settings. **Save** reconnects a stream that is playing. If an output
does not open, another is tried.

If `rtkit` is installed, the daemon asks it for real-time priority to avoid dropouts. It
releases the sound device 15 seconds after the player stops.

If the soundtrack stops with an error, it found no track it could play. Press Play to try
again.
