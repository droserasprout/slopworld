//! An agent's generated face (`face.ts`) as inline SVG. The caller sizes it to a
//! whole multiple of the 12-cell grid (24px or 36px) so cells stay crisp.

import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { FACE_GRID, faceFor, type Hat } from "./face";
import "./faces.css";

export function AgentFace(props: { seed: string; hat?: Hat; class?: string }): JSX.Element {
  const face = () => faceFor(props.seed, props.hat !== undefined);
  return (
    <svg
      class={["agent-face", props.class]}
      viewBox={`0 0 ${FACE_GRID} ${FACE_GRID}`}
      shape-rendering="crispEdges"
      aria-hidden="true"
      style={{
        "--face-hue": String(face().hue),
        "--hat-hue": typeof props.hat === "number" ? String(props.hat) : undefined,
      }}
    >
      <path class="agent-face-fill" d={face().paths.fill} />
      <path class="agent-face-shade" d={face().paths.shade} />
      <path class="agent-face-ink" d={face().paths.ink} />
      <Show when={props.hat !== undefined}>
        <path class={["agent-face-hat", { grey: props.hat === "grey" }]} d={face().paths.hat} />
        <path class={["agent-face-brim", { grey: props.hat === "grey" }]} d={face().paths.brim} />
      </Show>
    </svg>
  );
}
