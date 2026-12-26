# Human documentation

The mdBook in `docs/` owns user procedures; notes own implementation constraints. The README
owns the overview and is included by `docs/src/introduction.md`, where
`tools/docs/introduction.py` adapts its links and images.

## Writing

- Put each fact on one page. Tours and the FAQ link to it. FAQ questions need stable
  anchors.
- Open a guide page with what the thing is and the common path. Limits, exceptions and
  recovery come after it, under their own headings.
- Write full sentences, one idea each, and link where the reader goes next rather than on
  every noun. The README is the exception: it is the map of the book, so each feature in its
  list links to its page, once.
- Explain workflows, consequences and constraints that are not obvious. Do not copy settings
  menus, preset values or every field into prose. Exhaustive lists belong in references, and
  only where readers need them to use a contract, such as API fields or configuration
  syntax.
- Edit for the reader, never to a size target. Cutting by percentage leaves pages short and
  unreadable.
- Do not mention or link to these notes in the book. If a reader needs something from a
  note, say it on the page or link to the source.
- Keep short related topics together. Include the root changelog rather than copying it.

`SUMMARY.md` owns navigation, and directories match its sections.

## Theme and pictures

`docs/theme/` owns presentation and follows the landing page: `site/site.css` for type and
controls, and SlopWorld Moss in `web/src/ui/themes/builtins.json` for colors. Its fonts and
the Introduction's live scene are links into `site/`.

The still art in `docs/src/images/theme/` is drawn by the landing's own code. Run
`just generate-docs-art` after changing `site/afterhours/` or the markers in `site/pins.js`.
`slopworld.css` picks each section's part of the scene by its directory name, and a new
section shows the moon until it has one. The Introduction's cards are the README's first
list, with icons matched by link.

A shared link shows a picture from `site/previews/`: one for the landing page, one for each
section of the book. Run `just generate-previews` after changing the art, a section's name or
the order of the sections. `tools/docs/previews.py` runs in `just docs-build`, not in
`docs-serve`: it gives every page its title, its first paragraph as the description, its
address and its section's picture. Addresses leave out `.html`, because Cloudflare Pages
redirects those and a preview service would follow the redirect in circles.

Rebase `index.hbs` when mdBook is upgraded and update the workflow's pin with it, or the
override will hide fixes in the upstream template. Details of the cursor and scrollbar stay
beside their stylesheet and script.

Screenshots are right-aligned images before their text, and `.screenshot-stack` groups them.
Keep the PNG originals, generate JPEG copies with `just docs-images`, and reference the
copies. Logos and inline artwork use their own layout.

## Checks and generation

`tools/docs/check_book.py` validates navigation and repository links.
`tools/docs/constants.py` fills release examples from the shared version metadata, so use
its constants instead of copied versions. It must leave the Markdown sources and the
changelog, which people maintain, untouched. CI watches both the metadata and the changelog.

See [Contributing](../docs/src/development/contributing.md#documentation) for maintenance,
the [API reference](../docs/src/reference/api.md) for public contracts, and [wire
protocol](protocol-wire.md) for who owns the generators.
