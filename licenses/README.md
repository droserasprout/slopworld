# Third-party notices

This directory is the canonical source for bundled third-party license texts and
attribution. `just generate-licenses` copies it into `mod/About/ThirdPartyNotices/`
and copies the root project `LICENSE` into `mod/About/LICENSE`. Release archives,
Arch packages, and the sidecar image also carry readable copies. These notices
cover the bundled assets and mod runtime libraries; they are not a complete
inventory of software installed in the sidecar. The generated
[Rust dependency table](rust-dependencies.md) lists crate versions and license
metadata; it does not include their full license texts or notices.

| Component | License | Full text | Attribution and use |
| --- | --- | --- | --- |
| [Clap](https://github.com/clap-rs/clap) and its additional dependencies | MIT (selected where dual-licensed) | [License texts](clap/README.md) | `slopctl` argument parsing, help, and diagnostics. |
| [globset](https://github.com/BurntSushi/ripgrep/tree/master/crates/globset) | MIT (selected from Unlicense OR MIT) | [License](globset/LICENSE-MIT) | Andrew Gallant; daemon search path filters. |
| [bstr](https://github.com/BurntSushi/bstr) | MIT (selected from MIT OR Apache-2.0) | [License](bstr/LICENSE-MIT) | Andrew Gallant; byte-string support for globset. |
| [Jiff](https://github.com/BurntSushi/jiff) and its time-zone/atomic support dependencies | MIT (selected where dual-licensed) | [License texts](jiff/) | Named-zone calendar scheduling in the daemon. |
| Audio scheduling dependencies | MIT and MPL-2.0 | [Licenses and source](audio/README.md) | CPAL callback real-time scheduling through RealtimeKit. |
| RimWorld Tame designator | RimWorld EULA | [License](rimworld/EULA.txt) | Ludeon Studios Inc.; `UI/Designators/Tame` from RimWorld 1.6, mirrored, scaled, and rotated for the documentation cursors. |
| Slopcar Rust dependencies | MIT | [Full dependency notices](slopcar/THIRD-PARTY-NOTICES.txt) | Host-side container launcher; generated from its locked Cargo graph by `just generate-sidecar-licenses`. |
| [Classic Console Neue](https://webdraft.hu/fonts/classic-console/) | MIT | [License](classic-console-neue/LICENSE.txt) | DeeJayy, 2011–2025; printable ASCII glyphs rendered into the loading-screen atlas. |
| [Noto Emoji](https://github.com/googlefonts/noto-emoji) | SIL OFL 1.1 | [License](noto-emoji/LICENSE.txt) | Google; glyphs rendered into emoji atlases and application icons. |
| [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) | MIT | [License](material-icon-theme/LICENSE.txt) | Material Extensions; selected SVGs rendered into file icons. |
| [Symbols Nerd Font 3.5.1](https://github.com/ryanoasis/nerd-fonts) | MIT | [License](nerd-fonts/LICENSE) | Ryan L McIntyre and contributors; build input for action icons. See the [upstream notices](nerd-fonts/UPSTREAM-NOTICES.txt) for glyph sets. |
| [Codicons](https://github.com/microsoft/vscode-codicons) | CC BY 4.0 | [License](nerd-fonts/licenses/codicons/LICENSE.txt) | Microsoft; action glyphs rendered, scaled, and tinted by SlopWorld. |
| Font Awesome glyphs | CC BY 4.0 | [License](nerd-fonts/licenses/font-awesome/LICENSE.txt) | Upstream glyph license preserved with Symbols Nerd Font. |
| Material Design glyphs | Apache 2.0 | [License](nerd-fonts/licenses/materialdesign/Apache-2.0.txt) | See the [Pictogrammers notice](nerd-fonts/licenses/materialdesign/LICENSE). |
| Octicons glyphs | MIT | [License](nerd-fonts/licenses/octicons/LICENSE) | Upstream glyph license preserved with Symbols Nerd Font. |
| Pomicons glyphs | SIL OFL 1.1 | [License](nerd-fonts/licenses/pomicons/LICENSE) | Reserved Font Name: Pomicons. |
| Powerline Extra glyphs | MIT | [License](nerd-fonts/licenses/powerline-extra/LICENSE) | Upstream glyph license preserved with Symbols Nerd Font. |
| Powerline Symbols glyphs | MIT | [License](nerd-fonts/licenses/powerline-symbols/LICENSE.txt) | Upstream glyph license preserved with Symbols Nerd Font. |
| [Unicode emoji data 17.0](https://www.unicode.org/emoji/17.0/) | Unicode License v3 | [License](unicode/LICENSE.txt) | Unicode, Inc.; emoji sequence catalog generated from `emoji-test.txt`. |
| [Harmony](https://github.com/pardeike/Harmony) | MIT | [License](runtime/0Harmony.LICENSE.txt) | Andreas Pardeike; mod runtime library. |
| Google.Protobuf | BSD 3-Clause | [License](runtime/Google.Protobuf.LICENSE.txt) | Mod runtime library. |
| [markdown-it](https://github.com/markdown-it/markdown-it) with entities, linkify-it, mdurl, uc.micro and punycode.js | MIT; entities BSD 2-Clause | [License texts](markdown-it/) | Vitaly Puzrin, Alex Kocharin and contributors; web client Markdown reader. |
| [DOMPurify](https://github.com/cure53/DOMPurify) | Apache 2.0 (selected from MPL-2.0 OR Apache-2.0) | [License](dompurify/LICENSE) | Cure53 and contributors; web client Markdown HTML sanitizing. |
| [fflate](https://github.com/101arrowz/fflate) | MIT | [License](fflate/LICENSE) | Arjun Barrett; web client WebSocket message inflation. |
| AngleSharp | MIT | [License](runtime/AngleSharp.LICENSE.txt) | Mod HTML parser. |
| Markdig | BSD 2-Clause | [License](runtime/Markdig.LICENSE.txt) | Mod runtime library. |
| Newtonsoft.Json | MIT | [License](runtime/Newtonsoft.Json.LICENSE.txt) | Mod runtime library. |
| Tmds.DBus.Protocol | MIT | [License](runtime/Tmds.DBus.Protocol.LICENSE.txt) | Tom Deseyn and contributors; mod desktop integration. |
| Tomlyn | BSD 2-Clause | [License](runtime/Tomlyn.LICENSE.txt) | Mod runtime library. |

The bundled `clacon2.ttf` identifies its license as MIT and carries the copyright
notice reproduced above. The glyph notices describe the bundled Symbols Nerd
Font; SlopWorld's action icons use Codicons.

SlopWorld's own MIT license stays in the repository root as `LICENSE` and ships
with the mod as `About/LICENSE`. Generated copies must not be edited.
