# Mod source layout

Paths are relative to `mod/Source/SlopWorld/`. Directories group responsibilities,
not assemblies; the SDK project discovers production C# sources recursively.

The mod no longer builds. On 2026-12-05 the folders the TS client fully reimplements were
deleted (`Client/`;
`UI/Async`, `UI/CommandPalette`, `UI/Fonts`, `UI/MarkdownPreview`, `UI/Scrolling`, `UI/Sessions`,
`UI/Usage`, `UI/Views/Board`, `UI/Views/Tasks`, most of `UI/Workspace`; platform fonts, clipboard,
windowing and idle inhibition). The agent, project and Library editors (`UI/Agents` except
`AgentPresentation.cs`, `UI/Forms`, `UI/Views/Projects`, `UI/Views/Library`, `BrowseDialog`) followed
once `web/e2e/editors.spec.ts` covered them. `Client/Generated`, `Application/Jukebox`, `UI/Agents`,
`UI/Browsing`, `UI/Chrome`, `UI/Dialogs`, `UI/Jukebox`, `UI/Theme`, `UI/Views/Conversation` and
`UI/Text` except the terminal sprite owners followed on 2026-12-05, when no open ledger row read them,
and `UI/Readers` and `UI/Workspace` once the reader rows and top bar matched (`web/src/views/readers/readerStatus.ts`).
Rows below that name them are history. What remains is
kept as the reference for rows still open in the parity ledger.
Handwritten types use `SlopWorld`. The generator no longer emits C# protobuf types.

| Area | Responsibility |
| --- | --- |
| `Bootstrap/` | Startup, profile gating, and the RimWorld mod entry point. |
| `Application/` | Features that outlive a map, including [jukebox playback](mod-jukebox.md). |
| `Platform/` | Child processes, native window control, and Linux Fontconfig queries. Harmony hooks stay in `Patches/`. |
| `Client/` | Connection and daemon-backed state. `SessionHub/` coordinates services; see [client ownership](mod-client.md). |
| `Settings/`, `Serialization/` | Profile preferences, persistence, and shared format adapters. Callers validate feature schemas. |
| `Sim/`, `Patches/` | Remaining game lifecycle and Harmony integration, respectively. |
| `UI/Chrome/`, `UI/Theme/` | Shared controls, geometry, styling, and icons. See [chrome](mod-ui-chrome.md). |
| `UI/Fonts/` | Shared font discovery, family identity, selection labels, and UI font application. Terminal metrics and fallback policy stay in `UI/Terminal/Rendering/`. |
| `UI/Display/`, `UI/Cursor/` | Window-wide effects and cursor rendering, independent of terminal caches. |
| `UI/Workspace/`, `UI/Sidebar/` | Panel placement, host chrome, and sidebar navigation. See [workspace](ui-dynamic-layout-architecture.md) and [sidebar](mod-sidebar.md). |
| `UI/Browsing/`, `UI/Readers/`, `UI/Views/` | Shared scopes/trees, reader lifetime, and feature views. See [readers](mod-file-readers.md). |
| `UI/Forms/`, `UI/Dialogs/`, `UI/Async/` | Reusable fields, window lifetimes, and request guards. Callers own validation and transport. See [focus](ui-focus.md) and [dialogs](mod-ui-windows.md). |
| `UI/Terminal/` | Terminal rendering and the panel. Input, history and links were deleted on 2026-12-05 after the TS client covered them (`web/src/hub/terminal.ts`, `web/src/terminal/`, `web/src/views/terminal/`); see [terminal](mod-terminal.md). |
| `UI/Settings/` | Deleted on 2026-12-05 after the Audio page comparison; the pages live in `web/src/views/settings/`. `Settings/` stays while kept jukebox and terminal code reads it. |

Game-free source linking belongs to [C# tests](test-csharp.md) and
[IPC benchmarks](../bench/ipc/README.md).
