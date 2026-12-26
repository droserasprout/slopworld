"""Give every page of the built book what a shared link shows: title, text and picture.

mdBook has one description for the whole book, so this fills each page's head after the
build. The pictures are drawn by `just generate-previews`, one per section.
"""

from html import escape
from html.parser import HTMLParser
from pathlib import Path

from tools import ROOT

SITE = 'https://slopworld.space/'
PLACEHOLDER = '<meta name="description" content="">'
LONGEST = 200
# mdBook's own pages: not in the navigation, and not meant to be shared.
SKIPPED = {'404.html', 'print.html', 'toc.html'}


class Opening(HTMLParser):
    """Read a chapter's title and its first paragraph outside tables, lists and callouts."""

    ASIDES = frozenset({'blockquote', 'table', 'ul', 'ol', 'details'})

    def __init__(self, text: str) -> None:
        super().__init__(convert_charrefs=True)
        self.title = ''
        self.text = ''
        self._main = False
        self._asides = 0
        self._reading = ''
        self._buffer = ''
        self.feed(text)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == 'main':
            self._main = True
        elif tag in self.ASIDES:
            self._asides += 1
        elif self._main and not self._asides and ((tag == 'h1' and not self.title) or (tag == 'p' and not self.text)):
            self._reading, self._buffer = tag, ''

    def handle_endtag(self, tag: str) -> None:
        if tag == 'main':
            self._main = False
        elif tag in self.ASIDES:
            self._asides -= 1
        elif tag == self._reading:
            text = ' '.join(self._buffer.split())
            if tag == 'h1':
                self.title = text
            else:
                self.text = text
            self._reading = ''

    def handle_data(self, data: str) -> None:
        if self._reading:
            self._buffer += data


def shorten(text: str) -> str:
    """Cut at the last whole sentence that fits, or at a word if there is none."""
    if len(text) <= LONGEST:
        return text
    head = text[: LONGEST + 1]
    end = max(head.rfind(mark) for mark in ('. ', '! ', '? '))
    if end >= LONGEST // 3:
        return head[: end + 1]
    return head[: LONGEST - 1].rsplit(' ', 1)[0].rstrip(',;:') + '…'


def head(page: Path, text: str, pictures: set[str]) -> str:
    """Build the tags of one page, named by its path in the book."""
    opening = Opening(text)
    if not opening.title:
        raise ValueError(f'{page}: no title for its preview')
    # The book opens with the Introduction, which is also a page of its own.
    front = page.as_posix() in ('index.html', 'introduction.html')
    section = 'introduction' if front else page.parts[0]
    if section not in pictures:
        raise ValueError(f'{page}: no preview picture for its section; run `just generate-previews`')
    title = 'SlopWorld docs' if front else f'{opening.title} · SlopWorld docs'
    # Cloudflare Pages redirects addresses that end in .html.
    url = f'{SITE}docs/' + ('' if front else page.with_suffix('').as_posix())
    summary = shorten(opening.text)
    description = [('name', 'description', summary), ('property', 'og:description', summary)] if summary else []
    tags = [
        *description,
        ('property', 'og:type', 'website' if front else 'article'),
        ('property', 'og:site_name', 'SlopWorld'),
        ('property', 'og:url', url),
        ('property', 'og:title', title),
        ('property', 'og:image', f'{SITE}previews/{section}.png'),
        ('property', 'og:image:type', 'image/png'),
        ('property', 'og:image:width', '1280'),
        ('property', 'og:image:height', '640'),
        ('property', 'og:image:alt', 'Pixel art from the SlopWorld docs: a forest at night, with a fire lookout'),
        ('name', 'twitter:card', 'summary_large_image'),
    ]
    lines = [f'<link rel="canonical" href="{escape(url)}">']
    lines += [f'<meta {kind}="{name}" content="{escape(value)}">' for kind, name, value in tags]
    return '\n        '.join(lines)


def fill(book: Path, pictures: set[str]) -> int:
    count = 0
    for path in sorted(book.rglob('*.html')):
        page = path.relative_to(book)
        # The scene's frame is not a chapter.
        if page.as_posix() in SKIPPED or page.parts[0] == 'afterhours':
            continue
        text = path.read_text(encoding='utf-8')
        if text.count(PLACEHOLDER) != 1:
            raise ValueError(f'{page}: expected one empty description; build the book again')
        path.write_text(text.replace(PLACEHOLDER, head(page, text, pictures)), encoding='utf-8')
        count += 1
    return count


def main() -> None:
    pictures = {path.stem for path in (ROOT / 'site/previews').glob('*.png')}
    print(f'Previews for {fill(ROOT / "docs/book", pictures)} pages.')


if __name__ == '__main__':
    main()
