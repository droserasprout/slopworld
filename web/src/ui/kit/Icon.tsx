//! An action icon from the shared manifest (`assets/icons/manifest.toml`):
//! a Codicon drawn as an inline SVG path in the
//! current text color, or an emoji. Size follows the font size unless set.

import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { CODICONS, EMOJI_ICONS, GLYPH_VIEWBOX, type IconSlot } from "../icons/glyphs";

export type { IconSlot };

export function Icon(props: { slot: IconSlot; class?: string; size?: string }): JSX.Element {
  // Read the slot inside JSX so an icon follows a slot that changes (fold, play/pause).
  const path = () => (CODICONS as Record<string, string>)[props.slot];
  return (
    <Show
      when={path()}
      fallback={
        <span class={["icon", "icon-emoji", props.class]} aria-hidden="true">
          {(EMOJI_ICONS as Record<string, string>)[props.slot]}
        </span>
      }
    >
      {(d) => (
        <svg
          class={["icon", props.class]}
          viewBox={GLYPH_VIEWBOX}
          aria-hidden="true"
          style={props.size ? { width: props.size, height: props.size } : undefined}
        >
          <path d={d()} fill="currentColor" />
        </svg>
      )}
    </Show>
  );
}
