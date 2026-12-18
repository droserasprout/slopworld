# Third-party licenses

SlopWorld is MIT-licensed. Its binaries also carry Rust crates, the web client's npm
packages, and vendored artwork, each credited as below.

## Where the notices are

| Place | What it shows |
| --- | --- |
| Settings > About | Each crate, npm package, artwork set and runtime tool, with its license and a link |
| `THIRD_PARTY_LICENSES` in every package and in the sidecar image | Each shipped crate, npm package and artwork set, with the full license texts it carries |

The notices file sits next to SlopWorld's own `LICENSE`:

| Package | Path |
| --- | --- |
| Debian (`slopd`, `slopctl`, `slopworld`) | `/usr/share/doc/<package>/THIRD_PARTY_LICENSES` |
| Fedora and Arch (`slopd`, `slopctl`, `slopworld`) | `/usr/share/licenses/<package>/THIRD_PARTY_LICENSES` |
| Sidecar image | `/usr/share/licenses/slopworld/THIRD_PARTY_LICENSES` |

## How the notices file is made

Each release build generates the file with `tools/licenses/notices.py`, from the same
dependency graphs as the About page. It finds the crates linked into the product with
`cargo metadata` and reads their `LICENSE*`, `COPYING*`, `NOTICE*` and similar files
from Cargo's registry sources. For `slopd` (and so the image) and the desktop app, it
adds the shipped npm packages from `web/node_modules` and the artwork license files
listed in `tools/licenses/client_components.toml`. Each distinct license text is
printed once; each component points to its texts and to where its source is published.

The script needs only the build's Cargo registry and the installed client
dependencies. To preview the file:

```sh
just client-install
uv run --locked python -m tools.licenses.notices slopd /tmp/THIRD_PARTY_LICENSES
```

The other products are `slopctl` and `desktop`.

## Vendored assets

Each vendored font or icon set keeps its license text beside it:

| Asset | License file |
| --- | --- |
| Material Icon Theme (`assets/fileicons/`) | `assets/fileicons/LICENSE` |
| Codicons, drawn from the Symbols Nerd Font (`assets/icons/`) | `assets/icons/LICENSE-Codicons` |
| Symbols Nerd Font (`assets/fonts/nerd-symbols/`) | `assets/fonts/nerd-symbols/LICENSE`, with each icon set's license in `README-upstream.md` |
| Noto Color Emoji (`assets/fonts/noto-emoji/`) | `assets/fonts/noto-emoji/OFL.txt` |
| Classic Console Neue (`assets/fonts/clacon2.ttf`, daemon tests only) | `assets/fonts/LICENSE-clacon2` |

When you add shipped artwork, add its license file and an `[[assets]]` entry with
`license_file` in `client_components.toml`. Then run `just generate-client-attributions`.

## Colour schemes

The built-in palettes in `web/src/ui/themes/builtins.json` that are not SlopWorld's own
are ports. The terminal colours are taken as published. The UI colours give each
upstream colour the role its source gives it. Where that misses the contrast floors in
`web/tests/themes.test.ts`, only the colour's OKLCH lightness moves; hue and chroma stay.

| Palette | Source |
| --- | --- |
| Adwaita Dark, Adwaita Light | libadwaita `src/stylesheet/_colors.scss` and `_palette.scss` (GNOME, LGPL-2.1-or-later); terminal colours from GNOME Console |
| Dracula | [Dracula specification](https://draculatheme.com/spec) (Zeno Rocha, MIT) |
| Gruvbox Dark | [morhetz/gruvbox](https://github.com/morhetz/gruvbox) (Pavel Pertsev, MIT) |
| Monokai | [Monokai.tmTheme](https://monokai.nl/attic/textmate/Monokai.tmTheme) (Wimer Hazenberg); secondary text from Base16 Monokai |
| Nord | [Nord colors and palettes](https://www.nordtheme.com/docs/colors-and-palettes) (Sven Greb, MIT) |
| One Dark | Atom `packages/one-dark-ui` and `one-dark-syntax` (GitHub, MIT) |
| Solarized Dark, Solarized Light | [altercation/solarized](https://github.com/altercation/solarized) (Ethan Schoonover, MIT) |
| Tango Dark, Tango Light | Tango Desktop Project palette (public domain); terminal colours from GNOME Terminal's Tango scheme |
| VS Code Dark+ | VS Code `theme-defaults` and the color registry defaults (Microsoft, MIT) |

## Accepted licenses

The `[licenses] allow` list in `deny.toml` holds the accepted licenses. `just deps-audit`
checks both Rust locks against it with cargo-deny; `just generate-client-attributions`
and `just generate-check-client-attributions` apply it to the shipped npm packages. A
dependency under any other license, such as GPL or AGPL, fails these checks. Before
adding a license to the list, check that SlopWorld's distribution meets its terms.
