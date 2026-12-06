//! Edits the daemon-owned station preset, including private stream URLs.

import type { JSX } from "@solidjs/web";
import { createSignal, For, onCleanup } from "solid-js";
import type { JukeboxService } from "../../app/services/jukebox";
import type { Station } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Field, Status } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";

export function editStation(jukebox: JukeboxService, station?: Station): void {
  openDialog(
    station ? "Edit station" : "Add station",
    (close) => <StationEditor jukebox={jukebox} station={station} close={close} />,
    { wide: true, resizable: true },
  );
}

export function removeStation(jukebox: JukeboxService, station: Station): void {
  openDialog("Remove station", (close) => (
    <StationMutation
      jukebox={jukebox}
      close={close}
      label="Remove station"
      danger
      run={() => jukebox.deletePreset(station.id)}
    >
      <p>Remove {station.metadata?.name || station.id} from the daemon catalog?</p>
    </StationMutation>
  ));
}

function StationEditor(props: { jukebox: JukeboxService; station?: Station; close: () => void }) {
  let sequence = 0;
  const empty = () => ({ id: sequence++, key: "", rate: 0, url: "" });
  const [rows, setRows] = createSignal(
    props.station?.streams.map((stream) => ({
      ...stream,
      id: sequence++,
    })) ?? [empty()],
  );
  const read = (fields: FormData, key: string) => String(fields.get(key) ?? "").trim();

  return (
    <StationMutation
      jukebox={props.jukebox}
      close={props.close}
      label="Save station"
      run={(fields) => {
        const original = props.station;
        return props.jukebox.savePreset(
          {
            id: read(fields, "id"),
            defaultRate: Number(read(fields, "default-rate")),
            metadata: {
              name: read(fields, "name"),
              donate: original?.metadata?.donate,
              titleRegex: read(fields, "title-regex"),
            },
            streams: rows().map(({ id }) => ({
              rate: Number(read(fields, `rate-${id}`)),
              key: read(fields, `key-${id}`),
              url: read(fields, `url-${id}`),
            })),
          },
          original?.id,
        );
      }}
    >
      <div class="jukebox-editor-fields">
        <Field label="Station ID">
          <input class="input" name="id" value={props.station?.id ?? ""} readonly={!!props.station} required />
        </Field>
        <Field label="Name">
          <input class="input" name="name" value={props.station?.metadata?.name ?? ""} required />
        </Field>
        <Field label="Title regex">
          <input class="input" name="title-regex" value={props.station?.metadata?.titleRegex ?? ""} />
        </Field>
        <Field label="Default bitrate (kbps)" hint="0 uses the first stream.">
          <input
            class="input"
            type="number"
            name="default-rate"
            min="0"
            max="4294967295"
            value={props.station?.defaultRate ?? 0}
            required
          />
        </Field>
      </div>
      <For each={rows()}>
        {(row) => (
          <fieldset class="jukebox-stream">
            <legend>Stream</legend>
            <Field label="Stream URL">
              <input class="input" type="url" name={`url-${row.id}`} value={row.url} required />
            </Field>
            <div class="jukebox-toolbar">
              <Field label="Bitrate (kbps)">
                <input
                  class="input"
                  type="number"
                  min="1"
                  max="4294967295"
                  name={`rate-${row.id}`}
                  value={row.rate || ""}
                  required
                />
              </Field>
              <Field label="Stream key">
                <input class="input" name={`key-${row.id}`} value={row.key} />
              </Field>
              <Button
                disabled={rows().length <= 1}
                onClick={() => setRows((previous) => previous.filter(({ id }) => id !== row.id))}
              >
                Remove stream
              </Button>
            </div>
          </fieldset>
        )}
      </For>
      <Button onClick={() => setRows((previous) => [...previous, empty()])}>Add stream</Button>
    </StationMutation>
  );
}

function StationMutation(props: {
  jukebox: JukeboxService;
  close: () => void;
  label: string;
  danger?: boolean;
  run: (fields: FormData) => Promise<void>;
  children: JSX.Element;
}) {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const endpoint = props.jukebox.hub.endpointIdentity.get();
  let sending = false;
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  return (
    <form
      class="jukebox-editor"
      onSubmit={async (event) => {
        event.preventDefault();
        if (sending) return;
        if (props.jukebox.hub.endpointIdentity.get() !== endpoint) {
          setError("The daemon endpoint changed. Reopen the station dialog.");
          return;
        }
        sending = true;
        const request = ++revision;
        const generation = props.jukebox.hub.generation;
        const fields = new FormData(event.currentTarget);
        setError("");
        setBusy(true);
        try {
          await props.run(fields);
          // The daemon applied it, even across a reconnect: a kept form would only add it twice.
          if (request === revision) props.close();
        } catch (error) {
          if (request !== revision) return;
          setError(
            generation === props.jukebox.hub.generation
              ? describeError(error)
              : "The connection changed while saving. Check the station list before trying again.",
          );
        } finally {
          sending = false;
          if (request === revision) setBusy(false);
        }
      }}
    >
      <fieldset class="jukebox-inputs" disabled={busy()}>
        {props.children}
      </fieldset>
      <Status busy={busy()} error={error()} />
      <div class="jukebox-toolbar">
        <Button disabled={busy()} onClick={props.close}>
          Cancel
        </Button>
        <Button kind={props.danger ? "danger" : "primary"} type="submit" disabled={busy()}>
          {props.label}
        </Button>
      </div>
    </form>
  );
}
