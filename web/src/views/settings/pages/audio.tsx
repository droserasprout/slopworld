//! Audio settings share playback and station management with Jukebox.

import { onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { Resource } from "../../../hub/resource";
import { openSession } from "../../../sidebar/agents/AgentsTree";
import { Button, Checkbox, Status } from "../../../ui/kit/Fields";
import { type Column, Selector, Table } from "../../../ui/kit/Selector";
import { useValue } from "../../../ui/reactive";
import { openJukeboxHistory } from "../../jukebox/JukeboxHistory";
import { recognizeLabel, serverUnavailable } from "../../jukebox/jukeboxMenu";
import { editStation, removeStation } from "../../jukebox/StationEditor";
import { type ConfigField, DaemonForm, daemonSettings } from "../ConfigPage";
import { controls, Group, ResetControl, SettingRow } from "../controls";

export function AudioSettings() {
  const app = useApp();
  const {
    hub,
    services: { jukebox },
  } = app;
  const c = controls();
  const capabilities = useValue(hub.capabilities);
  const status = useValue(hub.status);
  const presets = useValue(jukebox.presets.value);
  const catalog = useValue(jukebox.catalog.value);
  const loading = useValue(jukebox.presets.loading);
  const error = useValue(jukebox.presets.error);
  const playback = useValue(jukebox.playback);
  const playbackError = useValue(jukebox.error);
  const shared = useValue(jukebox.shared.value);
  const hidden = useValue(jukebox.hidden);
  const muted = useValue(jukebox.muted);
  const canPlay = useValue(jukebox.canPlay);
  const output = useValue(jukebox.output);
  const localSelection = useValue(jukebox.selection);
  const openingSpotify = useValue(jukebox.openingSpotify);
  const recognition = useValue(jukebox.recognition);
  const recognizable = () => playback().phase === "playing" && !playback().spotify && !playback().playlist;
  const online = () => status().kind === "connected";
  const host = () => output() === "host";
  const defaultVolume = () => (host() ? 1 : 0.5);
  const spotify = () => capabilities()?.ncspot === true;
  // This device plays Spotify through librespot; the daemon host through ncspot.
  const spotifyHere = () => !host() && capabilities()?.librespot === true;
  onSettled(() => jukebox.presets.retain());

  const sources = () => [
    { id: "spotify", name: "Spotify", available: host() ? spotify() : spotifyHere() },
    ...(catalog() ?? []).map((station) => ({
      id: station.id,
      name: station.metadata?.name || station.id,
      available: true,
    })),
  ];
  const tune = () => [
    ...(!hidden().includes("spotify") && (host() ? spotify() : spotifyHere())
      ? [{ value: "spotify", label: "Spotify" }]
      : []),
    ...(catalog() ?? [])
      .filter((station) => !hidden().includes(station.id))
      .flatMap((station) =>
        station.streams.map((stream) => ({
          value: `${station.id}:${stream.key}`,
          label: `${station.metadata?.name || station.id} · ${stream.rate} kbps`,
        })),
      ),
  ];
  const selection = () => {
    // Read both so the selector follows either output.
    void shared();
    void localSelection();
    return jukebox.currentSource();
  };
  const columns: readonly Column<ReturnType<typeof sources>[number]>[] = [
    { label: "Source", cell: (source) => source.name },
    { label: "Available", cell: (source) => (source.available ? "Yes" : "Unavailable") },
    {
      label: "Show",
      cell: (source) => {
        const label = `Show ${source.name}`;
        const show = () => !hidden().includes(source.id);
        const set = (visible: boolean) => {
          const next = visible ? hidden().filter((id) => id !== source.id) : [...hidden(), source.id];
          if (next.length) c.set("device", "radioHiddenSources", next);
          else c.reset("device", "radioHiddenSources");
        };
        return (
          <div class="settings-inline">
            <Checkbox
              label={label}
              checked={show}
              onChange={set}
              disabled={!source.available}
              title={
                source.available
                  ? undefined
                  : source.id === "spotify" && host()
                    ? "The daemon host does not have ncspot"
                    : source.id === "spotify"
                      ? "This device cannot play Spotify"
                      : undefined
              }
            />
            <ResetControl label={label} reset={show() ? undefined : () => set(true)} />
          </div>
        );
      },
    },
    {
      label: "Actions",
      cell: (source) => (
        <Show when={presets()?.find((entry) => entry.id === source.id)}>
          {(preset) => (
            <div class="settings-actions">
              <Button disabled={!online()} onClick={() => editStation(jukebox, preset())}>
                Edit
              </Button>
              <Button disabled={!online()} onClick={() => removeStation(jukebox, preset())}>
                Remove
              </Button>
            </div>
          )}
        </Show>
      ),
    },
  ];
  return (
    <>
      <Group title="Playback" scope="device">
        <SettingRow
          label="Volume"
          reset={
            canPlay() && playback().volume !== defaultVolume()
              ? () => {
                  jukebox.setVolume(defaultVolume());
                  if (!host()) c.reset("device", "radioVolume");
                }
              : undefined
          }
        >
          <input
            aria-label="Volume"
            type="range"
            min="0"
            max="100"
            value={Math.round(playback().volume * 100)}
            onChange={(event) => {
              const volume = event.currentTarget.valueAsNumber / 100;
              jukebox.setVolume(volume);
              if (!host()) c.set("device", "radioVolume", volume);
            }}
          />
        </SettingRow>
        <SettingRow
          label="Mute"
          reset={
            muted()
              ? () => {
                  jukebox.mute(false);
                  c.reset("device", "radioMute");
                }
              : undefined
          }
        >
          <Checkbox bare label="Mute" checked={muted} onChange={(value) => jukebox.mute(value)} />
        </SettingRow>
        <Show when={hub.transport.kind === "browser"}>
          <SettingRow
            label="Playback location"
            reset={
              !host()
                ? () => {
                    jukebox.setOutput("host");
                    c.reset("device", "radioOutput");
                  }
                : undefined
            }
          >
            <Selector<"host" | "local">
              label="Playback location"
              value={output}
              options={[
                { value: "host", label: "Daemon host" },
                { value: "local", label: "This browser" },
              ]}
              onChange={(value) => jukebox.setOutput(value)}
            />
          </SettingRow>
        </Show>
        <SettingRow label="Tune">
          <Selector
            label="Tune"
            value={selection}
            options={tune()}
            disabled={!canPlay() || openingSpotify()}
            placeholder="Select source"
            onChange={(choice) => {
              if (choice === "spotify" && !host())
                void jukebox.playSpotifyHere((session) => openSession(session, true));
              else if (choice === "spotify") void jukebox.openSpotify((session) => openSession(session, true));
              else {
                const colon = choice.indexOf(":");
                jukebox.playStation(choice.slice(0, colon), choice.slice(colon + 1));
              }
            }}
          />
        </SettingRow>
        <div class="settings-actions">
          <Button disabled={!canPlay()} onClick={() => jukebox.shuffle()}>
            Random
          </Button>
          <Button disabled={playback().phase !== "playing"} onClick={() => void jukebox.like()}>
            Like current song
          </Button>
          <Button onClick={openJukeboxHistory}>History</Button>
          <Show when={capabilities()?.songrec && recognizable()}>
            <Button onClick={() => (recognition().running ? jukebox.cancelRecognition() : void jukebox.recognize())}>
              {recognizeLabel(recognition())}
            </Button>
          </Show>
        </div>
        <Status error={playbackError() || playback().error || (host() ? serverUnavailable(app) : undefined)}>
          {muted() ? "Muted." : `Now playing: ${playback().title || playback().label || "nothing"}`}
        </Status>
        {/* The recognition line: what it listens to, or the last failure to retry. */}
        <Show when={recognition().running || recognition().error}>
          <Status busy={recognition().running} error={recognition().error || undefined}>
            Recognizing…
          </Status>
        </Show>
        {/* Local playback stops with the page; only the shared player outlives this client. */}
        <Show when={host()}>{c.check("device", "radioStopOnExit", "Stop on exit", true)}</Show>
      </Group>
      <Group title="Sources" scope="daemon">
        <small class="field-hint">Choose which sources appear in the jukebox.</small>
        <Button disabled={!online()} onClick={() => editStation(jukebox)}>
          Add station
        </Button>
        <Status busy={loading()} error={error()} />
        <Table rows={sources()} columns={columns} />
      </Group>
      <RadioOutput />
    </>
  );
}

const SYSTEM_DEVICES: Readonly<Record<string, string>> = { pulse: "PulseAudio", default: "System default" };

/** `AudioPage.DeviceLabel`: system routes by name, others by name and id. */
export function deviceLabel(device: { id: string; name?: string }): string {
  const system = SYSTEM_DEVICES[device.id];
  if (system) return system;
  return !device.name || device.name === device.id ? device.id : `${device.name} (${device.id})`;
}

function RadioOutput() {
  const { hub } = useApp();
  const capabilities = useValue(hub.capabilities);
  return (
    <Show
      when={capabilities()?.audioPlayback}
      fallback={
        <Group title="Radio output" scope="daemon">
          <small class="field-hint">This server has no audio output.</small>
        </Group>
      }
    >
      <RadioOutputForm />
    </Show>
  );
}

function RadioOutputForm() {
  const { hub } = useApp();
  const resource = new Resource(hub, { load: (hub) => hub.call("audioOutputs", "GET") });
  const outputs = useValue(resource.value);
  const busy = useValue(resource.loading);
  const error = useValue(resource.error);
  const state = useValue(hub.status);
  onSettled(() => resource.retain());
  const name = (id: string) => deviceLabel(outputs()?.devices.find((device) => device.id === id) ?? { id });
  const draft = useValue(daemonSettings(hub).draft("audio-output").values);
  const auto = () => outputs()?.autoDevices[draft()["daemon.audio_output.backend"] || "auto"];
  // The daemon reports which system Auto resolved to under the "auto" key.
  const autoSystem = () => SYSTEM_DEVICES[outputs()?.autoDevices.auto ?? ""];
  const fields = (): readonly ConfigField[] => [
    {
      path: "daemon.audio_output.backend",
      label: "Audio system",
      options: () => [
        { value: "auto", label: autoSystem() ? `Auto (${autoSystem()})` : "Auto" },
        { value: "pulse", label: "PulseAudio" },
        { value: "default", label: "System default" },
      ],
    },
    {
      path: "daemon.audio_output.device",
      label: "Server device",
      options: () => {
        const devices = outputs()?.devices ?? [];
        const chosen = draft()["daemon.audio_output.device"] ?? "";
        // A saved device the host no longer lists stays visible instead of reading as Auto.
        const missing =
          chosen && outputs() && !devices.some(({ id }) => id === chosen)
            ? [{ value: chosen, label: `${chosen} (unavailable)` }]
            : [];
        return [
          { value: "", label: auto() ? `Auto (${name(auto()!)})` : "Auto" },
          ...devices.map((device) => ({ value: device.id, label: deviceLabel(device) })),
          ...missing,
        ];
      },
    },
  ];
  return (
    <>
      <Group title="Radio output" scope="daemon">
        <Button disabled={busy() || state().kind !== "connected"} onClick={() => void resource.refresh()}>
          Refresh devices
        </Button>
        <Status busy={busy()} error={error()}>
          {outputs()?.activeDevice ? `Using: ${name(outputs()!.activeDevice!)}` : undefined}
        </Status>
      </Group>
      <DaemonForm
        id="audio-output"
        fields={fields()}
        save={async (_, apply) => {
          const generation = hub.generation;
          await apply();
          if (generation === hub.generation) await resource.refresh();
        }}
      />
    </>
  );
}
