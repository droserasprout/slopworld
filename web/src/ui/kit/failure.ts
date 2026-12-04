//! A failed user action the user should see (mod `UiLayout.Fail`): a transient notice,
//! not a dialog. Launch failures keep their own alert ("Session failed to start").

import { describeError } from "../../protocol/wire";
import { showNotice } from "./notice";

export function fail(title: string, error: unknown): void {
  const message = typeof error === "string" ? error : describeError(error);
  showNotice(title ? `${title}: ${message}` : message, "danger");
}
