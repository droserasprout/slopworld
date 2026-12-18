# Third-party licenses

SlopWorld is MIT-licensed. Bundled crates, npm packages and artwork are credited in:

- Settings > About, with each license and a link (runtime tools too).
- `THIRD_PARTY_LICENSES`, with full texts, beside `LICENSE`:
  - Debian: `/usr/share/doc/<package>/`
  - Fedora and Arch: `/usr/share/licenses/<package>/`
  - Sidecar image: `/usr/share/licenses/slopworld/`

## How the notices file is made

Release builds run `tools/licenses/notices.py` on About's dependency graphs: linked
crates with their license files, plus, for `slopd` (and the image)
and `desktop`, npm packages from `web/node_modules` and the artwork in
`tools/licenses/client_components.toml`. Preview one (`slopd`, `slopctl` or `desktop`):

```sh
just client-install
uv run --locked python -m tools.licenses.notices slopd /tmp/THIRD_PARTY_LICENSES
```

## Vendored assets

Each keeps its license beside it:

- Material Icon Theme, `assets/fileicons/LICENSE`
- Codicons, from the Symbols Nerd Font, `assets/icons/LICENSE-Codicons`
- Symbols Nerd Font, `assets/fonts/nerd-symbols/LICENSE`, per icon set in `README-upstream.md`
- Noto Color Emoji, `assets/fonts/noto-emoji/OFL.txt`
- Classic Console Neue (daemon tests only), `assets/fonts/LICENSE-clacon2`

New shipped artwork needs its license file and an `[[assets]]` entry with
`license_file` in `client_components.toml`; then run `just generate-client-attributions`.

## Colour schemes

Non-SlopWorld palettes in `web/src/ui/themes/builtins.json` are ports. Terminal
colours are as published; UI colours keep their upstream roles, with only OKLCH
lightness moved to meet the contrast floors in `web/tests/themes.test.ts`.

| Palette | Source |
| --- | --- |
| Adwaita Dark/Light | libadwaita `_colors.scss`, `_palette.scss` (GNOME, LGPL-2.1-or-later); terminal from GNOME Console |
| Dracula | [Dracula specification](https://draculatheme.com/spec) (Zeno Rocha, MIT) |
| Gruvbox Dark | [morhetz/gruvbox](https://github.com/morhetz/gruvbox) (Pavel Pertsev, MIT) |
| Monokai | [Monokai.tmTheme](https://monokai.nl/attic/textmate/Monokai.tmTheme) (Wimer Hazenberg); secondary text from Base16 Monokai |
| Nord | [Nord palettes](https://www.nordtheme.com/docs/colors-and-palettes) (Sven Greb, MIT) |
| One Dark | Atom `one-dark-ui`, `one-dark-syntax` (GitHub, MIT) |
| Solarized Dark/Light | [altercation/solarized](https://github.com/altercation/solarized) (Ethan Schoonover, MIT) |
| Tango Dark/Light | Tango Desktop Project (public domain); terminal from GNOME Terminal's Tango |
| VS Code Dark+ | VS Code `theme-defaults` and color registry defaults (Microsoft, MIT) |

## Accepted licenses

`[licenses] allow` in `deny.toml` lists them. `just deps-audit` checks both Rust
locks; `just generate-client-attributions` and `generate-check-client-attributions`
check shipped npm packages. Others, such as GPL or AGPL, fail. Before allowing one,
check that SlopWorld's distribution meets its terms.
