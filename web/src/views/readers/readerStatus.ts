//! What a reader pane shows of its file, shared by its Open row and the top bar.
//!
//! Captured reader props own the file identity; the session's label and live title
//! never name it. A reader is a CodeMirror view, editor or diff pane (`CodeView.tsx`)
//! or a native Markdown/image reader (`ReaderView.tsx`).

import type { BrowseScope } from "../../app/services/projects";
import type { IconSlot } from "../../ui/icons/glyphs";
import { isImage } from "../files/fileTypes";

export type ReaderAction = "view" | "edit" | "diff";

export interface ReaderStatus {
  readonly action: ReaderAction;
  readonly icon: IconSlot;
  /** File name, "Working changes" for a whole-checkout diff. */
  readonly title: string;
  /** Checkout (unless main) and the path inside it; a diff names only its checkout. */
  readonly context: string;
  /** Mark the main checkout with the root icon when other checkouts of its project are shown. */
  readonly mainRoot: boolean;
  readonly tooltip: string;
}

const name = (path: string) => path.replace(/\/+$/, "").split("/").pop() ?? "";
const join = (separator: string, ...parts: (string | undefined)[]) => parts.filter(Boolean).join(separator);

/** The reader action of a pane, or null for panes that are not file readers. */
export function readerAction(view: string, props: Readonly<Record<string, string>>): ReaderAction | null {
  if (view === "code") return props.intent === "edit" || props.intent === "diff" ? props.intent : "view";
  return view === "reader" ? "view" : null;
}

/**
 * @param scope the checkout the reader captured (`props.scope`), when still known.
 * @param soleMain whether the main checkout is the only one of its project shown.
 */
export function readerStatus(
  view: string,
  props: Readonly<Record<string, string>>,
  options: {
    scope?: BrowseScope;
    soleMain?: boolean;
    session?: string;
  } = {},
): ReaderStatus | null {
  const action = readerAction(view, props);
  if (!action) return null;
  const { scope } = options;
  const relative = (props.path ?? "").replace(/^\/+/, "");
  const main = !!scope && scope.worktree === "main";
  const checkout = main ? "" : (scope?.name ?? "");
  const mainRoot = main && !options.soleMain;
  const title =
    action === "diff"
      ? relative && relative !== "."
        ? name(relative)
        : "Working changes"
      : name(relative) || (action === "edit" ? "Editor" : "File viewer");
  const context = action === "diff" ? checkout : join(" · ", checkout, relative);
  const absolute = scope && relative ? `${scope.root.replace(/\/+$/, "")}/${relative}` : (scope?.root ?? relative);
  // Native readers show what they render; code panes show their action.
  const icon: IconSlot =
    view === "reader"
      ? isImage(title)
        ? "image_preview"
        : "markdown_preview"
      : action === "edit"
        ? "edit"
        : action === "diff"
          ? "diff"
          : "eye";
  const tooltip = join(
    "\n",
    title,
    absolute,
    join(" · ", scope?.project, scope ? (main ? "Main worktree" : checkout) : ""),
    options.session ? `Session: ${options.session}` : "",
  );
  return { action, icon, title, context, mainRoot, tooltip };
}

/** Which side a diff shows, from its label (`staged-NAME`, `diff-NAME`): the title has the name. */
export function diffSide({ label = "", path }: Readonly<Record<string, string>>): string {
  const side = path ? (/^(diff|staged|unstaged|committed)-/.exec(label)?.[1] ?? label) : label;
  return side === "diff" ? "" : side;
}

/** Whether the project's shown checkouts are only its main one. */
export function soleMainCheckout(scope: BrowseScope | undefined, selected: readonly BrowseScope[]): boolean {
  if (!scope) return false;
  const shown = selected.filter(({ projectId }) => projectId === scope.projectId);
  return shown.length > 0 && shown.every(({ worktree }) => worktree === "main");
}
