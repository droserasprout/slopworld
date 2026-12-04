//! A header icon button of a sidebar tab (mod `Sidebar.Chrome.Tab`). Filter buttons
//! light up while their filter is active and reset it on a middle click.

import type { JSX } from "@solidjs/web";
import "./browse/browse.css";

export function TabAction(props: {
  icon: string;
  tip: string;
  active?: boolean;
  /** Middle-click resets the filter; the tip says so. */
  reset?: () => void;
  run: (anchor: HTMLElement) => void;
}): JSX.Element {
  const tip = () => props.reset ? `${props.tip} Middle-click to reset this filter.` : props.tip;
  return (
    <button type="button" class={["browse-action", "tab-action", { active: props.active }]} title={tip()} aria-label={tip()}
      aria-pressed={props.active === undefined ? undefined : props.active ? "true" : "false"}
      onClick={(event) => props.run(event.currentTarget)}
      onAuxClick={(event) => {
        if (event.button !== 1 || !props.reset) return;
        event.preventDefault();
        props.reset();
      }}
      onMouseDown={(event) => { if (event.button === 1) event.preventDefault(); }}>
      <span class="browse-icon" aria-hidden="true"
        style={{ "mask-image": `url(${props.icon})`, "-webkit-mask-image": `url(${props.icon})` }} />
    </button>
  );
}
