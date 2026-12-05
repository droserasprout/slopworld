# UI artwork

`assets/icons/manifest.toml` maps semantic action-icon slots to pinned Codicon glyphs or
emoji; `assets/icons/web.toml` adds web-only slots. `tools/assets/web_icons.py`
(`just generate-icons`) extracts the glyphs as SVG paths into `web/src/ui/icons/glyphs.ts`,
with one common scale so relative glyph sizes survive. Emoji slots stay text. The icon
font is a build input, not a runtime dependency; its source and checksums live under
`assets/fonts/nerd-symbols/`, notices under `licenses/nerd-fonts/`.

File icons are vendored Material Icon Theme SVGs under `assets/fileicons/`; the web
client imports them directly and `tools/assets/fileicons.py` refetches them. Filename
matches precede longest-extension matches.

`tools/assets/artwork.py` owns shared fitting and publication without rewriting equal
bytes. `emoji_render.py` owns bundled Noto/Pango rendering for the icon's rose.

The application icon (`assets/appicon/slopworld.png`) and docs favicon share the
in-memory robot/rose composition; the favicon does not read a generated PNG. Use the
`generate-appicon`, `generate-favicon`, and `generate-icons` just recipes;
`generate-all` includes them.
