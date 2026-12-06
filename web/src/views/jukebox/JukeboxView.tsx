//! Workspace controls for shared host playback and independent browser radio.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { openSession } from "../../sidebar/agents/AgentsTree";
import { Button, Checkbox, EmptyState, Field, Select, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition } from "../registry";
import { editStation, removeStation } from "./StationEditor";
import "./jukebox.css";
import { Icon } from "../../ui/kit/Icon";

export const jukeboxView: ViewDefinition = {
  id: "jukebox",
  icon: "music",
  title: () => "Jukebox",
  component: JukeboxView,
};

const outputs = [
  { value: "host", label: "Server (shared)" },
  { value: "local", label: "This device" },
] as const;

function JukeboxView() {
  const app = useApp();
  const { jukebox } = app.services;
  const catalog = useValue(jukebox.catalog.value);
  const presets = useValue(jukebox.presets.value);
  const catalogLoading = useValue(jukebox.catalog.loading);
  const catalogError = useValue(jukebox.catalog.error);
  const presetsError = useValue(jukebox.presets.error);
  const presetsLoading = useValue(jukebox.presets.loading);
  const shared = useValue(jukebox.shared.value);
  const sharedError = useValue(jukebox.shared.error);
  const output = useValue(jukebox.output);
  const playback = useValue(jukebox.playback);
  const error = useValue(jukebox.error);
  const hidden = useValue(jukebox.hidden);
  const notices = useValue(jukebox.notices);
  const openingSpotify = useValue(jukebox.openingSpotify);
  const caps = useValue(app.hub.capabilities);
  const status = useValue(app.hub.status);
  const isHost = () => output() === "host";
  const online = () => status().kind === "connected";
  const canPlay = useValue(jukebox.canPlay);
  const busy = () => playback().phase === "starting";
  const playing = () => playback().phase === "playing";
  const needsGesture = () => playback().phase === "gesture";
  const spotify = () => isHost() && shared()?.selection?.ncspot;
  const label = () => playback().title || playback().label || "No source selected";
  const action = () => (busy() || playing() ? "Pause" : needsGesture() ? "Click to start" : "Play");

  onSettled(() => jukebox.presets.retain());

  return (
    <section class="jukebox-view">
      <section class="jukebox-player" aria-label="Playback">
        <div class="jukebox-toolbar">
          <div class="jukebox-now">
            <span class="muted">{playing() ? "Now playing" : busy() ? "Starting…" : "Selected source"}</span>
            <strong class="jukebox-title">{label()}</strong>
          </div>
          <Field label="Output">
            <Select
              value={output}
              options={app.hub.transport.kind === "browser" ? outputs : outputs.slice(0, 1)}
              onChange={(value) => jukebox.setOutput(value)}
            />
          </Field>
        </div>
        <div class="jukebox-toolbar">
          <Button disabled={!canPlay() || spotify()} title="Previous" onClick={() => jukebox.previous()}>
            <Icon slot="previous" />
          </Button>
          <Button kind="primary" disabled={!canPlay()} onClick={() => jukebox.toggle()}>
            {action()}
          </Button>
          <Button disabled={!canPlay() || spotify()} title="Next" onClick={() => jukebox.next()}>
            <Icon slot="next" />
          </Button>
          <Button disabled={!canPlay() || spotify()} title="Shuffle" onClick={() => jukebox.shuffle()}>
            <Icon slot="shuffle" />
          </Button>
          <label class="jukebox-volume">
            <span>Volume</span>
            <input
              type="range"
              min="0"
              max="100"
              value={Math.round(playback().volume * 100)}
              disabled={!canPlay()}
              onChange={(event) => {
                const volume = event.currentTarget.valueAsNumber / 100;
                jukebox.setVolume(volume);
                if (!isHost()) app.services.preferences.set("device", "radioVolume", volume);
              }}
            />
          </label>
          <Checkbox checked={notices} label="Track notices" onChange={(value) => jukebox.setNotices(value)} />
        </div>
        <Show when={online() && caps() && (isHost() ? !caps()?.audioPlayback : !caps()?.radioRelay)}>
          <Status>
            {isHost() ? "Host audio is unavailable on this daemon." : "Radio relay is unavailable on this daemon."}
          </Status>
        </Show>
        <Status error={error() || playback().error || (isHost() ? sharedError() : undefined)} />
      </section>

      <section class="jukebox-section" aria-label="Music">
        <h2>Music</h2>
        <div class="jukebox-toolbar">
          <Show when={!hidden().includes("ost")}>
            <Button disabled={!canPlay()} onClick={() => jukebox.pickOst()}>
              Play soundtrack
            </Button>
          </Show>
          <Show when={isHost() && caps()?.ncspot && !hidden().includes("spotify")}>
            <Button
              disabled={!canPlay() || openingSpotify()}
              onClick={() => {
                void jukebox.openSpotify((session) => openSession(session, true));
              }}
            >
              {openingSpotify() ? "Opening ncspot…" : "Open Spotify"}
            </Button>
          </Show>
        </div>
      </section>

      <section class="jukebox-section" aria-label="Radio stations">
        <header class="jukebox-toolbar">
          <h2>Radio stations</h2>
          <Button disabled={!online()} onClick={() => editStation(jukebox)}>
            Add station
          </Button>
        </header>
        <Status busy={catalogLoading() || presetsLoading()} error={catalogError() || presetsError()} />
        <Show when={catalog()?.length === 0}>
          <EmptyState>No stations are configured.</EmptyState>
        </Show>
        <For each={catalog()?.filter(({ id }) => !hidden().includes(id))} keyed={(station) => station.id}>
          {(station) => {
            const preset = () => presets()?.find(({ id }) => id === station().id);
            const name = () => station().metadata?.name || station().id;
            return (
              <article class="jukebox-station">
                <h3>{name()}</h3>
                <div class="jukebox-toolbar">
                  <For each={station().streams}>
                    {(stream) => (
                      <Button
                        disabled={!canPlay()}
                        title={`Play ${name()} at ${stream.rate} kbps`}
                        onClick={() => jukebox.playStation(station().id, stream.key)}
                      >
                        {stream.rate} kbps
                      </Button>
                    )}
                  </For>
                  <Show when={preset()}>
                    {(entry) => (
                      <div class="jukebox-toolbar jukebox-station-actions">
                        <Button
                          disabled={!online()}
                          title={`Edit ${name()}`}
                          onClick={() => editStation(jukebox, entry())}
                        >
                          Edit
                        </Button>
                        <Button
                          disabled={!online()}
                          title={`Remove ${name()}`}
                          onClick={() => removeStation(jukebox, entry())}
                        >
                          Remove
                        </Button>
                      </div>
                    )}
                  </Show>
                </div>
              </article>
            );
          }}
        </For>
      </section>
    </section>
  );
}
