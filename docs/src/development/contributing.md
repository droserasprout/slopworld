# Contributing

## Repository layout

`slopd/` holds the daemon and host CLIs, `web/` the client and desktop shell,
`docker/` the sidecar, `tools/` Python tooling, `just/` component recipes, `docs/`
this book and `notes/` implementation notes.

## Development workflow

Use just recipes ([Build from source](build.md)) and the
[house rules](https://github.com/droserasprout/slopworld/blob/main/notes/core-house-rules.md).
No pull requests.

## Documentation

Install the mdBook version CI uses:
`cargo install mdbook --version 0.5.4 --locked`.

- `just docs-build` builds `docs/book/`, checks links, anchors and `SUMMARY.md`,
  and assembles `docs/site/` with the landing demo (run `just client-install` first).
- `just docs-check` rechecks a built book; `just tools-test tools/docs` tests the checker.
- `just docs-serve` serves the book.
- `just docs-images [QUALITY]` writes a JPEG beside each PNG in `docs/src/`
  (default quality 15). Point links at the JPEGs yourself.

List new pages in `SUMMARY.md` and keep incoming anchors. Link files outside the
book by repository URL. The Introduction includes `README.md`. Regenerate API
inventories instead of editing them. Procedures go in the book, implementation
constraints in `notes/`; explain behavior rather than listing menus.

Every docs push is built and checked. `human-docs` and `road-to-release` publish
previews; pushes and manual runs on `main`, and releases, publish production.
