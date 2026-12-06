//! Drag payloads between the sidebar tree and pane groups. A pane id moves an open
//! pane; a session name opens that session's terminal where it is dropped.

export const PANE_MIME = "application/x-slop-pane";
export const SESSION_MIME = "application/x-slop-session";

export function isPaneDrag(event: DragEvent): boolean {
  const types = event.dataTransfer?.types ?? [];
  return types.includes(PANE_MIME) || types.includes(SESSION_MIME);
}
