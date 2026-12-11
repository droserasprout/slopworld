//! Hover buttons of a file row, wherever files are listed.

import { type AppContext, useApp } from "../../app/context";
import { baseName, type FileTarget } from "../../app/services/files";
import { editInEditor, viewFile } from "../../views/files/FileMenu";
import { isImage, isText } from "../../views/files/fileTypes";
import { openFileDiff } from "../../views/git/gitDiffs";
import { type RowAct, RowActions } from "./BrowseRows";

/** Text files offer View and Edit, changed ones Diff; images offer View; SVG is both. */
function rowActs(app: AppContext, target: FileTarget): RowAct[] {
  const name = baseName(target.path);
  if (isImage(name) && !isText(name)) return ["view"];
  if (!isText(name)) return [];
  return app.services.git.changedFile(target) ? ["view", "edit", "diff"] : ["view", "edit"];
}

/** `before` runs ahead of the action, to close a list that covers the workspace. */
export function FileRowActions(props: { target: FileTarget; before?: () => void }) {
  const app = useApp();
  const act = (action: RowAct) => {
    const target = props.target;
    props.before?.();
    if (action === "view") viewFile(app, target);
    else if (action === "edit") editInEditor(app, target);
    else openFileDiff(app, target);
  };
  return <RowActions acts={rowActs(app, props.target)} run={act} />;
}
