//! A failed user action the user should see (mod `UiLayout.Fail`).

import { describeError } from "../../protocol/wire";
import { showAlert } from "./prompts";

export function fail(title: string, error: unknown): void {
  showAlert({ title, message: typeof error === "string" ? error : describeError(error), primary: "Close", danger: true });
}
