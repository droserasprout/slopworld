//! Image reader body: the daemon's bounded bytes as an image URL,
//! fit to the pane or at 100%, over a checkerboard so transparency shows.
//! Checkout bytes are untrusted (any agent can write them): see `imageUrl`.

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

/**
 * A URL for showing checkout bytes in an `<img>`. SVG is a document that can carry script,
 * and a `blob:` URL has the app's origin: opened as a top-level page (dragged to the tab
 * bar, Open Image in New Tab) it would run that script with the app's cookie and pairing
 * proof. A `data:` URL always gets an opaque origin, so SVG gets one of those; a CSP on
 * the app would not help, since a blob document opened by the browser does not inherit it.
 * Raster types cannot run script and keep the cheaper blob URL. Release either kind with
 * `URL.revokeObjectURL`, which ignores `data:` URLs.
 */
export function imageUrl(bytes: Uint8Array, name: string): string {
  const type = imageMime(bytes, name);
  if (type === "image/svg+xml") return `data:${type};base64,${base64(bytes)}`;
  return URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type }));
}

function base64(bytes: Uint8Array): string {
  // `String.fromCharCode` takes its arguments on the stack, so feed it in chunks.
  let binary = "";
  for (let start = 0; start < bytes.length; start += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000));
  }
  return btoa(binary);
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
            draggable={false}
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
