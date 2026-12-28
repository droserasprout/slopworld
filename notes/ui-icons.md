# UI artwork

**Action icons.** `assets/icons/manifest.toml` maps semantic slots to pinned Codicon glyphs
or emoji. `tools/assets/web_icons.py` extracts the glyphs as SVG paths into
`web/src/ui/icons/glyphs.ts`, with one common scale so that their relative sizes survive.
The icon font is a build input and not a runtime dependency; its source and checksums are in
`assets/fonts/nerd-symbols/`.

**File icons** are vendored Material Icon Theme SVGs in `assets/fileicons/`, imported
directly by the client. `tools/assets/fileicons.py` fetches them again.

**The application icon** (`assets/appicon/slopworld.png`) and the docs favicon share one
robot-and-rose composition in memory; the favicon does not read a generated PNG.

Use `just generate-icons`, `generate-appicon` and `generate-favicon`; `generate-all`
includes them.
