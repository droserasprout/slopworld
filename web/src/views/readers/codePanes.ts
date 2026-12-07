//! Route file actions into CodeMirror panes, preserving preview and pin identities.
import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { openFileView, type ReaderCollection } from "./targets";

export function openCodeFile(
  app: AppContext,
  file: FileTarget,
  intent: "view" | "edit",
  line: number,
  source: ReaderCollection,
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
