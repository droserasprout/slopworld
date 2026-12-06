//! Image reader body: the daemon's bounded bytes as an object URL,
//! fit to the pane or at 100%, over a checkerboard so transparency shows.

import { createEffect, createSignal, Show } from "solid-js";
import { Status } from "../../ui/kit/Fields";

/** The type to label bytes with: sniffed from the header, SVG by name (it has none). */
function imageMime(bytes: Uint8Array, name: string): string {
  const at = (offset: number, text: string) =>
    [...text].every((char, index) => bytes[offset + index] === char.charCodeAt(0));
  if (bytes[0] === 0x89 && at(1, "PNG")) return "image/png";
  if (bytes[0] === 0xff && bytes[1] === 0xd8) return "image/jpeg";
  if (at(0, "GIF8")) return "image/gif";
  if (at(0, "RIFF") && at(8, "WEBP")) return "image/webp";
  if (at(0, "BM")) return "image/bmp";
  if (at(4, "ftypavi")) return "image/avif";
  if (bytes[0] === 0 && bytes[1] === 0 && bytes[2] === 1 && bytes[3] === 0) return "image/x-icon";
  if (/\.svg$/i.test(name)) return "image/svg+xml";
  return "application/octet-stream";
}

export function imageUrl(bytes: Uint8Array, name: string): string {
  return URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: imageMime(bytes, name) }));
}

export interface ImageSize {
  width: number;
  height: number;
}

export function ReaderImage(props: {
  bytes: Uint8Array;
  name: string;
  actualSize: boolean;
  onToggle: () => void;
  onSize: (size: ImageSize | undefined) => void;
}) {
  const [url, setUrl] = createSignal("");
  const [failed, setFailed] = createSignal(false);
  createEffect(
    () => [props.bytes, props.name] as const,
    ([bytes, name]) => {
      const next = imageUrl(bytes, name);
      setFailed(false);
      setUrl(next);
      props.onSize(undefined);
      return () => URL.revokeObjectURL(next);
    },
  );
  return (
    <Show
      when={!failed()}
      fallback={<Status error={`Could not display image: the browser cannot decode ${props.name}.`} />}
    >
      <Show when={url()}>
        <div class={["reader-image-frame", { actual: props.actualSize }]}>
          <img
            class="reader-image"
            src={url()}
            alt={props.name}
            title={props.actualSize ? "Click to fit" : "Click for 100%"}
            onClick={() => props.onToggle()}
            onLoad={(event) => {
              const image = event.currentTarget;
              props.onSize(image.naturalWidth ? { width: image.naturalWidth, height: image.naturalHeight } : undefined);
            }}
            onError={() => {
              setFailed(true);
              props.onSize(undefined);
            }}
          />
        </div>
      </Show>
    </Show>
  );
}
