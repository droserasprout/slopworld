//! Git, Files and Search palette commands. Git actions pick one of the checkouts
//! the sidebar filter selects.

import type { AppContext } from "../../app/context";
import type { BrowseScope } from "../../app/services/projects";
import { openPaletteAt, pickerCommand } from "../../ui/CommandPalette";
import { fail } from "../../ui/kit/failure";
import type { Command } from "../../workspace/commands";
import { showCode } from "../browse/codeScreen";
import { commitStaged, stageAll, unstageAll } from "./gitActions";
import { diffAll } from "./gitDiffs";

export function browseCommands(app: AppContext): Command[] {
  const { files, git, projects, search } = app.services;
  const checkout = (id: string, title: string, run: (app: AppContext, scope: BrowseScope) => void) =>
    pickerCommand(app, {
      id,
      category: "Git",
      title,
      items: () => projects.selected.get(),
      label: (scope) => `${scope.project} / ${scope.name}  -  ${scope.root}`,
      empty: "(no available checkouts)",
      // The level can outlive the checkout: never fall back to another one.
      run: (scope) => {
        if (projects.selected.get().some((each) => each.key === scope.key)) run(app, scope);
        else fail("Git", "checkout is no longer available");
      },
    });
  return [
    { id: "files.reload", title: "Reload", category: "Files", group: "Refresh", run: () => files.refresh() },
    {
      id: "files.open",
      title: "Open File…",
      category: "Files",
      group: "View",
      run: () =>
        openPaletteAt(app, { title: "Files: Open File", command: "files.open", files: true, entries: () => [] }),
    },
    {
      id: "search.open",
      title: "Find in Files",
      category: "Search",
      group: "View",
      run: () => showCode(app, { search: true }),
    },
    {
      id: "search.run",
      title: "Run Search",
      category: "Search",
      run: () => {
        showCode(app, { search: true });
        search.submit();
      },
    },
    {
      id: "git.refresh",
      title: "Refresh",
      category: "Git",
      group: "Refresh",
      run: () => {
        for (const scope of projects.selected.get()) void git.fetch(scope);
      },
    },
    checkout("git.diff-all", "Diff All", diffAll),
    checkout("git.stage-all", "Stage All", stageAll),
    checkout("git.unstage-all", "Unstage All", unstageAll),
    checkout("git.commit-staged", "Commit Staged", commitStaged),
  ];
}
