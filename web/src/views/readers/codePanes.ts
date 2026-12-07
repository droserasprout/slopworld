//! Route file actions into the optional browser reader, preserving preview and pin identities.
import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { openFileView } from "./targets";

export function codeMirrorEnabled(app: AppContext): boolean {
  return app.services.preferences.layers.get().shared.codeMirror === true;
}

export function openCodeFile(
  app: AppContext,
  file: FileTarget,
  intent: "view" | "edit",
  line: number,
  source: string,
  pinned = false,
): void {
  openFileView(
    app,
    "code",
    { scope: file.scope.key, path: file.path, intent, line: String(line), source },
    ["scope", "path", "intent", "source"],
    pinned || intent === "edit",
  );
}
