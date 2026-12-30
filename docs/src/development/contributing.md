# Contributing

## Repository layout

`slopd/` holds the daemon and host CLIs, `web/` the client and desktop shell,
`docker/` the sidecar, `tools/` Python tooling, `just/` component recipes and `docs/`
this book.

## Development workflow

Open a pull request against `main`. Build and test with just recipes
([Build from source](build.md)), and run the [checks](build.md#checks) for the parts
you changed first. CI runs on pull requests from forks too, without publishing anything.

Code and documentation describe current behavior; development history stays in Git.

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
inventories instead of editing them. Explain behavior rather than listing menus, and
keep implementation details beside the code.

Every docs push is built and checked. `human-docs` and `road-to-release` publish
previews; pushes and manual runs on `main`, and releases, publish production.
