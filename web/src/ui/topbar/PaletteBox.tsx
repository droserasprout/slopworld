//! The top bar's box: a field to look at, the command palette when pressed, which opens over it.

import { useApp } from "../../app/context";
import { shortcutLabel } from "../../workspace/commands";
import { PALETTE_BOX_ID, PALETTE_HINT } from "../CommandPalette";
import { Icon } from "../kit/Icon";
import "./topbar.css";

export function PaletteBox() {
  const app = useApp();
  const chord = () => app.commands.keysFor("workspace.palette")[0];
  return (
    <button
      type="button"
      id={PALETTE_BOX_ID}
      class="palette-box"
      aria-label="Command palette"
      aria-haspopup="dialog"
      onClick={() => app.workspace.paletteOpen.set(true)}
    >
      <Icon slot="search" />
      <span class="palette-box-hint">{PALETTE_HINT}</span>
      {chord() ? <kbd class="key-chip">{shortcutLabel(chord()!)}</kbd> : undefined}
    </button>
  );
}
