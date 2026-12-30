# Third-party licenses

SlopWorld is licensed under MIT. The crates, npm packages and artwork it contains are
credited in two places:

- **Settings > About** lists them, and the tools SlopWorld runs, each with its license and a
  link.
- `THIRD_PARTY_LICENSES` has the full license texts. It is next to `LICENSE`:
  - Debian: `/usr/share/doc/<package>/`
  - Fedora and Arch: `/usr/share/licenses/<package>/`
  - Sidecar image: `/usr/share/licenses/slopworld/`

## How the notices file is made

Release builds write it with `tools/licenses/notices.py`, from the same lists that About
uses. Every product gets the license files of the crates linked into it. `slopd`, its image
and `desktop` contain the client, so they also get those of the npm packages in
`web/node_modules` and of the artwork in `tools/licenses/client_components.toml`.

To see the file for `slopd`, `slopctl` or `desktop`:

```sh
just client-install
uv run --locked python -m tools.licenses.notices slopd /tmp/THIRD_PARTY_LICENSES
```

## Vendored assets

Each asset has its license beside it:

- Material Icon Theme, `assets/fileicons/LICENSE`
- Codicons, from the Symbols Nerd Font, `assets/icons/LICENSE-Codicons`
- Symbols Nerd Font, `assets/fonts/nerd-symbols/LICENSE`, per icon set in `README-upstream.md`
- Noto Color Emoji, `assets/fonts/noto-emoji/OFL.txt`
- Classic Console Neue (daemon tests only), `assets/fonts/LICENSE-clacon2`

If you add artwork, add its license file and an `[[assets]]` entry with `license_file` in
`client_components.toml`. Then run `just generate-client-attributions`.

## Color schemes

The palettes in `web/src/ui/themes/builtins.json` that are not SlopWorld's own are ports.
Terminal colors are as published. Interface colors keep the role they have in the original,
and only their OKLCH lightness is changed, to reach the minimum contrast in
`web/tests/themes.test.ts`.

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

The licenses that dependencies may have are listed in `[licenses] allow` in `deny.toml`. Any
other, such as GPL or AGPL, fails the checks: `just deps-audit` for the Rust locks, and
`just generate-client-attributions` and `just generate-check-client-attributions` for the
npm packages. Before you allow another license, make sure that the way SlopWorld is
distributed meets its terms.
