# Native Markdown

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`UI/MarkdownPreview/` owns parsing, resources, layout, drawing, and selection for
Files and inline previews. Inline bodies need no file read, though highlighting may
still use the daemon. [Readers](mod-file-readers.md) owns replacement lifetime.

Local resources retain the captured project scope; the daemon enforces containment
and bounded reads/highlighter access. Remote/data images are not fetched. Replies
check document generation and viewport before applying. `BoundedImageDecoder` shares
Unity decoding with image readers: it cleans failed decodes; callers own successful
textures, including cleanup when memory-budget admission fails.

Markdig owns Markdown structure; AngleSharp repairs HTML blocks and tokenizes inline
HTML. Both supply decoded text/attributes to one display policy; do not decode twice.
Parsing has no resource loader or script integration. HTML support is display-only:
unrecognized markup stays faint text, comments disappear, and arbitrary classes do
not apply stylesheets. The book's `screenshot-stack` class uses separate image rows.

Preserve literal code whitespace through parsing and copy. Ordinary source newlines
become spaces; explicit breaks retain line boundaries. Floats belong to block flow;
quotes/lists contain their own, while slabs clear outer floats. Record line insets so
wrapping, drawing, selection, copy, and link hit testing share reflowed geometry.

Text pieces use the shared emoji atlas for catalog sequences. Sprite advances follow
line height; measurement, wrapping, drawing, and selection share that geometry.
Match catalog keys before Unicode text elements so joined emoji stay intact on Mono.
Clipboard text retains the original Unicode sequences.
`StyleSet` measurement retains whitespace advances even though native `CalcSize`
excludes trailing spaces; cached character widths and wrapped chunks share that rule.

The web client's reader (`web/src/views/markdown/`) uses markdown-it and DOMPurify
instead. Image sources move to `data-source` inside the sanitizer hook, before the
fragment reaches the page: setting `src` any later lets the browser fetch remote
images. Checkout images load through the daemon's image route; web images load lazily
with no referrer. The document is rebuilt only when its text or path changes: a rebuild
drops the selection, so reader inputs must be equality-checked memos, not reads of whole
preference layers, which change on every pane focus.
