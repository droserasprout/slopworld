//! The board's last refused or failed change. Shown above the lists, or in the open card's window.

import { Show } from "solid-js";
import { BoardIconButton } from "./BoardIconButton";

export function BoardError(props: { message: string | null; dismiss: () => void }) {
  return (
    <Show when={props.message}>
      {(message) => (
        <div class="board-error" role="alert">
          <span>{message()}</span>
          <BoardIconButton label="Dismiss" onClick={props.dismiss} />
        </div>
      )}
    </Show>
  );
}
