//! The board's small icon buttons: remove, cancel, dismiss and close, labelled for
//! screen readers and with a tooltip.

import { Icon, type IconSlot } from "../../ui/kit/Icon";

export function BoardIconButton(props: {
  /** The accessible name; also the tooltip unless `title` differs. */
  label: string;
  title?: string;
  icon?: IconSlot;
  /** Classes beside `board-icon-button`. */
  class?: string;
  disabled?: boolean;
  onClick: (event: MouseEvent) => void;
}) {
  return (
    <button
      type="button"
      class={["board-icon-button", props.class]}
      aria-label={props.label}
      title={props.title ?? props.label}
      disabled={props.disabled}
      onClick={(event) => props.onClick(event)}
    >
      <Icon slot={props.icon ?? "cross"} />
    </button>
  );
}
