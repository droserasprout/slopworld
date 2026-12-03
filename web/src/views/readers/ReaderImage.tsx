//! Scoped image loading and data URLs for the browser and Tauri shells.

import { createEffect, createSignal, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { Resource } from "../../hub/resource";
import { Status } from "../../ui/kit/Fields";

export function ReaderImage(props: { bytes: Uint8Array; alt: string }) {
  const [url, setUrl] = createSignal("");
  const [failed, setFailed] = createSignal(false);
  createEffect(() => props.bytes, (bytes) => {
    const mime = bytes[0] === 0x89 ? "image/png" : "image/jpeg";
    const reader = new FileReader();
    setUrl("");
    setFailed(false);
    reader.onload = () => {
      if (typeof reader.result === "string") setUrl(reader.result);
      else setFailed(true);
    };
    reader.onerror = () => setFailed(true);
    reader.readAsDataURL(new Blob([new Uint8Array(bytes)], { type: mime }));
    return () => {
      reader.onload = null;
      reader.onerror = null;
      if (reader.readyState === FileReader.LOADING) reader.abort();
    };
  });
  return (
    <Show when={!failed()} fallback={<Status error={`Could not display ${props.alt}.`} />}>
      <Show when={url()}>
        <img class="reader-image" src={url()} alt={props.alt} onError={() => setFailed(true)} />
      </Show>
    </Show>
  );
}

export function InlineImage(props: { target: FileTarget; alt: string }) {
  const { hub, services: { files } } = useApp();
  const [bytes, setBytes] = createSignal<Uint8Array>();
  const [error, setError] = createSignal("");
  createEffect(
    () => props.target,
    (target) => {
      const resource = new Resource(hub, { load: () => files.image(target) });
      const offValue = resource.value.subscribe((value) => setBytes(value ?? undefined));
      const offError = resource.error.subscribe((error) => setError(error ?? ""));
      setBytes(undefined);
      setError("");
      const release = resource.retain();
      return () => { release(); offValue(); offError(); };
    },
  );
  return <Show when={bytes()} fallback={<span title={error()}>{props.alt}</span>}>
    {(value) => <ReaderImage bytes={value()} alt={props.alt} />}
  </Show>;
}
