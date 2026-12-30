# Contributing

## Repository layout

- `slopd/` has the daemon and `slopctl`.
- `web/` has the client and the desktop shell.
- `docker/` has the sidecar.
- `tools/` has the Python tooling, and `just/` the recipes for each component.
- `docs/` has this book.

See [Architecture](architecture.md) for how they fit together.

## Development workflow

Open a pull request against `main`. Build and test with just recipes
([Build from source](build.md)), and run the [checks](build.md#checks) for the parts
you changed first. CI runs on pull requests from forks too, without publishing anything.

Code and documentation describe current behavior; development history stays in Git.

## Documentation

The book needs the mdBook version that CI uses:
`cargo install mdbook --version 0.5.4 --locked`.

- `just docs-serve` serves the book while you write.
- `just docs-build` builds it into `docs/book/` and checks links, anchors and `SUMMARY.md`.
  It also puts together the whole site, with the landing page's demo, in `docs/site/`. Run
  `just client-install` once before.
- `just docs-check` checks a built book again.
- `just tools-test tools/docs` tests the checker.
- `just docs-images [QUALITY]` writes a JPEG next to each PNG in `docs/src/`, with quality
  15 by default. Point links at the JPEGs yourself.

When you write for the book:

- Explain behavior instead of listing menus. Implementation details belong beside the code.
- Add new pages to `SUMMARY.md`. If you rename a heading that other pages link to, keep its
  old anchor.
- Link to files outside the book by their URL in the repository.
- The Introduction is `README.md`, so edit it there.
- The API routes page is generated. Run `just generate-api-docs` instead of editing it.

Every push that changes the docs is built and checked. Pushes to `main`, manual runs on it
and releases publish the site. Pushes to `human-docs` and `road-to-release` publish a
preview.
