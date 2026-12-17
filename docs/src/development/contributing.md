# Contributing

## Repository layout

`slopd/` holds the Rust daemon and host CLIs, `web/` the TypeScript client and its
Tauri desktop shell, `docker/` the sidecar image. Python tooling is the `tools`
package, grouped by responsibility with tests beside their owners. The root justfile
holds aggregate recipes; `just/` holds the component recipes. User documentation is
in `docs/`, implementation notes in `notes/`.

## Development workflow

Use just recipes; [Build from source](build.md) covers setup, builds, checks, and
coverage. Do not use pull requests. See the
[house rules](https://github.com/droserasprout/slopworld/blob/main/notes/core-house-rules.md).

## Documentation

Book builds and release validation need mdBook **0.5.4**, the version the
publication workflow and theme template use:

```sh
cargo install mdbook --version 0.5.4 --locked
```

`just docs-build` builds the book into `docs/book/` and checks local links, rendered
anchors, and that every page appears once in `docs/src/SUMMARY.md`; it also checks
that local links in repository READMEs and `notes/` point at existing files. It then
assembles the site in `docs/site/`: the landing page from `site/` at the root, with
the demo client built into `site/app/` (so it needs `just client-install` first), the
book under `/docs/`, `install.py` and the OST. `just docs-check` reruns the checks on
an already built book, `just tools-test tools/docs` tests the checker, and
`just docs-serve` serves the book locally.

Add new or moved pages to `SUMMARY.md` and keep incoming anchors when moving
sections. Link files outside the book by repository URL; relative links to source
or notes do not exist on the published site. The Introduction includes `README.md`
at build time, so edit README directly. Change generated API inventories through
their generator.

Screenshots are committed as PNG. `just docs-images` writes a heavily compressed
`.jpg` beside every PNG under `docs/src/` (quality 15 by default; `just docs-images 10`
compresses harder), keeping dimensions and turning transparency white. Link the JPEGs
yourself; the recipe does not rewrite links.

Keep user procedures in the book and implementation constraints in `notes/`.
Explain workflows and non-obvious behavior rather than transcribing menus, preset
lists, or editor fields; exact inventories belong only in references such as the API
or configuration syntax. Tours and the FAQ link to the page that owns a procedure.

The Documentation workflow runs the same build and checks on every branch push that
touches documentation and uploads the site. Pushes to `human-docs` and
`road-to-release` publish previews. Production publishes from a tagged release, or
from a manual run of the workflow on `main` between releases.
