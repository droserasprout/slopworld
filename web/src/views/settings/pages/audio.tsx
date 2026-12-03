//! Audio settings share playback and station management with Jukebox.

import { onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import type { LikedTrack } from "../../../app/services/jukebox";
import { Resource } from "../../../hub/resource";
import { openSession } from "../../../sidebar/agents/AgentsTree";
import { Button, Checkbox, Status } from "../../../ui/kit/Fields";
import { openDialog } from "../../../ui/kit/overlay";
import { Selector, Table, type Column } from "../../../ui/kit/Selector";
import { useValue } from "../../../ui/reactive";
import { editStation, removeStation } from "../../jukebox/StationEditor";
import { DaemonForm, daemonSettings, type ConfigField } from "../ConfigPage";
import { controls, Group, ResetControl, SettingRow } from "../controls";
import { formatLocal } from "../../../platform/locale";

export function AudioSettings() {
  const { hub, services: { jukebox } } = useApp();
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
  const online = () => status().kind === "connected";
  const host = () => output() === "host";
  const defaultVolume = () => host() ? 1 : 0.5;
  const spotify = () => capabilities()?.ncspot === true;
  onSettled(() => jukebox.presets.retain());

  const sources = () => [
    { id: "ost", name: "OST", available: capabilities()?.audioPlayback === true },
    { id: "spotify", name: "Spotify", available: spotify() },
    ...(catalog() ?? []).map((station) => ({ id: station.id, name: station.metadata?.name || station.id, available: true })),
  ];
  const tune = () => [
    ...(!hidden().includes("ost") && host() ? [{ value: "ost", label: "OST" }] : []),
    ...(!hidden().includes("spotify") && host() && spotify() ? [{ value: "spotify", label: "Spotify" }] : []),
    ...(catalog() ?? []).filter((station) => !hidden().includes(station.id)).flatMap((station) =>
      station.streams.map((stream) => ({ value: `${station.id}:${stream.key}`,
        label: `${station.metadata?.name || station.id} · ${stream.rate} kbps` }))),
  ];
  const selection = () => {
    const entry = host() ? shared()?.selection : localSelection();
    if (host() && shared()?.selection?.ncspot) return "spotify";
    if (entry?.station) return `${entry.station}:${entry.stream}`;
    return host() && shared()?.selection?.track ? "ost" : "";
  };
  const columns: readonly Column<ReturnType<typeof sources>[number]>[] = [
    { label: "Source", cell: (source) => source.name },
    { label: "Available", cell: (source) => source.available ? "Yes" : "Unavailable" },
    { label: "Show", cell: (source) => {
      const label = `Show ${source.name}`;
      const show = () => !hidden().includes(source.id);
      const set = (visible: boolean) => {
        const next = visible ? hidden().filter((id) => id !== source.id) : [...hidden(), source.id];
        if (next.length) c.set("device", "radioHiddenSources", next);
        else c.reset("device", "radioHiddenSources");
      };
      return <div class="settings-inline">
        <Checkbox label={label} checked={show} onChange={set} />
        <ResetControl label={label} reset={show() ? undefined : () => set(true)} />
      </div>;
    } },
    { label: "Actions", cell: (source) => <Show when={presets()?.find((entry) => entry.id === source.id)}>
      {(preset) => <div class="settings-actions">
        <Button disabled={!online()} onClick={() => editStation(jukebox, preset())}>Edit</Button>
        <Button disabled={!online()} onClick={() => removeStation(jukebox, preset())}>Remove</Button>
      </div>}
    </Show> },
  ];
  return <>
    <Group title="Playback" scope="device">
      <SettingRow label="Volume" reset={canPlay() && playback().volume !== defaultVolume() ? () => {
        jukebox.setVolume(defaultVolume());
        if (!host()) c.reset("device", "radioVolume");
      } : undefined}>
        <input aria-label="Volume" type="range" min="0" max="100" value={Math.round(playback().volume * 100)}
          onChange={(event) => {
            const volume = event.currentTarget.valueAsNumber / 100;
            jukebox.setVolume(volume);
            if (!host()) c.set("device", "radioVolume", volume);
          }} />
      </SettingRow>
      <SettingRow label="Mute" reset={muted() ? () => { jukebox.mute(false); c.reset("device", "radioMute"); } : undefined}>
        <Checkbox bare label="Mute" checked={muted} onChange={(value) => jukebox.mute(value)} />
      </SettingRow>
      <Show when={hub.transport.kind === "browser"}>
        <SettingRow label="Playback location" reset={!host() ? () => { jukebox.setOutput("host"); c.reset("device", "radioOutput"); } : undefined}>
          <Selector<"host" | "local"> label="Playback location" value={output} options={[
            { value: "host", label: "Daemon host" }, { value: "local", label: "This browser" },
          ]} onChange={(value) => jukebox.setOutput(value)} />
        </SettingRow>
      </Show>
      <SettingRow label="Tune"><Selector label="Tune" value={selection} options={tune()} disabled={!canPlay() || openingSpotify()}
        placeholder="Select source" onChange={(choice) => {
          if (choice === "ost") jukebox.soundtrack();
          else if (choice === "spotify") void jukebox.openSpotify((session) => openSession(session, true));
          else {
            const colon = choice.indexOf(":");
            jukebox.playStation(choice.slice(0, colon), choice.slice(colon + 1));
          }
        }} /></SettingRow>
      <div class="settings-actions">
        <Button disabled={!canPlay()} onClick={() => jukebox.random()}>Random</Button>
        <Button disabled={playback().phase !== "playing"} onClick={() => jukebox.like()}>Like current song</Button>
        <Button onClick={() => openDialog("Jukebox history", () => <History />, { wide: true })}>History</Button>
      </div>
      <Status error={playbackError() || playback().error}>{playback().title || playback().label}</Status>
      {c.check("device", "radioStopOnExit", "Stop on exit", true)}
    </Group>
    <Group title="Sources" scope="daemon">
      <Button disabled={!online()} onClick={() => editStation(jukebox)}>Add station</Button>
      <Status busy={loading()} error={error()} />
      <Table rows={sources()} columns={columns} />
    </Group>
    <RadioOutput />
  </>;
}

function RadioOutput() {
  const { hub } = useApp();
  const resource = new Resource(hub, { load: (hub) => hub.call("audioOutputs", "GET") });
  const outputs = useValue(resource.value);
  const busy = useValue(resource.loading);
  const error = useValue(resource.error);
  const state = useValue(hub.status);
  onSettled(() => resource.retain());
  const name = (id: string) => outputs()?.devices.find((device) => device.id === id)?.name || id;
  const draft = useValue(daemonSettings(hub).draft("audio-output").values);
  const auto = () => outputs()?.autoDevices[draft()["daemon.audio_output.backend"] || "auto"];
  const fields = (): readonly ConfigField[] => [
    { path: "daemon.audio_output.backend", label: "Audio system", options: () => [
      { value: "auto", label: "Auto" }, { value: "pulse", label: "PulseAudio" }, { value: "default", label: "System default" },
    ] },
    { path: "daemon.audio_output.device", label: "Server device", options: () => [
      { value: "", label: auto() ? `Auto (${name(auto()!)})` : "Auto" },
      ...(outputs()?.devices ?? []).map(({ id, name }) => ({ value: id, label: name || id })),
    ] },
  ];
  return <>
    <Group title="Radio output" scope="daemon">
      <Button disabled={busy() || state().kind !== "connected"} onClick={() => void resource.refresh()}>Refresh devices</Button>
      <Status busy={busy()} error={error()}>
        {outputs()?.activeDevice ? `Using ${name(outputs()!.activeDevice!)}` : undefined}
      </Status>
    </Group>
    <DaemonForm id="audio-output" fields={fields()} save={async (_, apply) => {
      const generation = hub.generation;
      await apply();
      if (generation === hub.generation) await resource.refresh();
    }} />
  </>;
}

function History() {
  const { services: { jukebox, preferences } } = useApp();
  const tracks = useValue(jukebox.likes);
  const layers = useValue(preferences.layers);
  const columns: readonly Column<LikedTrack>[] = [
    { label: "Track", cell: ({ title }) => title },
    { label: "Source", cell: ({ source }) => source },
    { label: "Liked", cell: ({ at }) => formatLocal(new Date(at), layers().device) },
  ];
  return <Table rows={tracks()} columns={columns} empty="No liked songs yet." />;
}
