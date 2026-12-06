//! Library palette commands: Run lists
//! runnable entries, Edit / Duplicate / Delete list entries that are not built in.

import type { AppContext } from "../../app/context";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import { refreshLibrary } from "../../sidebar/library/LibraryTab";
import { runnable } from "../../sidebar/library/libraryModel";
import { openPaletteAt } from "../../ui/CommandPalette";
import { fail } from "../../ui/kit/failure";
import type { Command, CommandChoice } from "../../workspace/commands";
import { editLibraryItem } from "./LibraryEditor";
import { removeItem, runItem } from "./libraryActions";

const KIND_WORDS: Record<string, string> = { prompt: "prompt", shell: "shell", fa: "fileaction", timer: "timer" };

export function libraryCommands(app: AppContext): Command[] {
  const items = () => app.services.library.items.value.get() ?? [];
  const pick =
    (include: (item: LibraryItem) => boolean, empty: string, act: (item: LibraryItem) => void) =>
    (): CommandChoice[] => {
      const list = items()
        .filter((item) => item.name && include(item))
        .map(
          (item): CommandChoice => ({
            label: `${item.name}  (${KIND_WORDS[item.kind ?? "prompt"] ?? "prompt"})`,
            run: () => act(item),
          }),
        );
      return list.length ? list : [{ label: empty, enabled: () => false }];
    };
  const picker = (id: string, title: string, entries: () => CommandChoice[]): Command => ({
    id,
    title,
    category: "Library",
    children: entries,
    run: () => openPaletteAt(app, { title: `Library: ${title}`, command: id, entries }),
  });
  return [
    picker(
      "library.run",
      "Run",
      pick(runnable, "(no library entries)", (item) => runItem(app, item)),
    ),
    picker(
      "library.edit",
      "Edit",
      pick(
        () => true,
        "(no library entries)",
        (item) => editLibraryItem(item),
      ),
    ),
    picker(
      "library.delete",
      "Delete",
      pick(
        () => true,
        "(no library entries)",
        (item) => removeItem(app, item),
      ),
    ),
    picker(
      "library.duplicate",
      "Duplicate",
      pick(
        () => true,
        "(no library entries)",
        (item) => editLibraryItem(item, true),
      ),
    ),
    {
      id: "library.refresh",
      title: "Refresh",
      category: "Library",
      group: "Refresh",
      run: () => void refreshLibrary(app).catch((error) => fail("Refresh the Library", error)),
    },
  ];
}
