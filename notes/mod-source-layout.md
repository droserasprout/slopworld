# Mod source layout

Paths are relative to `mod/Source/SlopWorld/`. Directories group responsibilities,
not assemblies; the SDK project discovers production C# sources recursively.

The mod does not build. It holds the game layer, which the web client does not replace,
and the reference for the terminal sprite-sequence port. Handwritten types use `SlopWorld`.

| Area | Responsibility |
| --- | --- |
| `Bootstrap/` | Startup, profile gating, and the RimWorld mod entry point. |
| `Platform/` | `ClientPlatform` and child processes, read by bootstrap and settings. Harmony hooks stay in `Patches/`. |
| `Settings/`, `Serialization/` | Profile preferences and their TOML adapter, read by the game layer. |
| `Sim/`, `Patches/` | Game lifecycle and Harmony integration, respectively. |
| `UI/Display/`, `UI/Cursor/`, `UI/MenuBackground/`, `UI/Colony/` | Window-wide effects, cursor, menu background and colony presentation. |
| `UI/Text/`, `UI/Terminal/Rendering/` | Sprite-sequence reference only: the text/symbol atlases, `TerminalSpriteSequences`, `SgrRun`, `TerminalColumns`. See [shared text](mod-ui-text.md). |

Game-free source linking belongs to [C# tests](test-csharp.md).
