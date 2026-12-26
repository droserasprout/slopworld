"""A shared docs link shows the page's own title, opening and section picture."""

from pathlib import Path

import pytest

from tools.docs.previews import LONGEST
from tools.docs.previews import PLACEHOLDER
from tools.docs.previews import Opening
from tools.docs.previews import fill
from tools.docs.previews import shorten


def page(body: str) -> str:
    return f'<head>{PLACEHOLDER}</head><body><h1>Menu</h1><p>Shortcuts</p><main>{body}</main></body>'


def test_opening_is_the_first_paragraph_of_the_chapter_itself() -> None:
    opening = Opening(
        page(
            '<p align="center"><img src="logo.png"></p><h1><a href="#x">Tom &amp; Jerry</a></h1>'
            '<blockquote><p>Warning</p></blockquote><ul><li><p>Item</p></li></ul>'
            '<p>Press <strong>F7</strong>\nto start.</p><p>Later.</p>'
        )
    )
    assert opening.title == 'Tom & Jerry'
    assert opening.text == 'Press F7 to start.'


def test_long_openings_end_at_a_sentence_or_a_word() -> None:
    sentence = 'A flow is a small program that runs your process from start to end. '
    assert shorten(sentence * 5) == (sentence * 2).strip()
    cut = shorten('word ' * 100)
    assert cut.endswith('word…')
    assert len(cut) <= LONGEST


def test_pages_get_clean_addresses_and_their_sections_picture(tmp_path: Path) -> None:
    (tmp_path / 'workspace').mkdir()
    flows = tmp_path / 'workspace/flows.html'
    flows.write_text(page('<h1>Flows</h1><p>Say "hi".</p>'))
    front = tmp_path / 'index.html'
    front.write_text(page('<h1>SlopWorld</h1><p>An IDE.</p>'))
    missing = tmp_path / '404.html'
    missing.write_text(page('<h1>Not found</h1>'))

    assert fill(tmp_path, {'introduction', 'workspace'}) == 2

    text = flows.read_text()
    assert '<meta property="og:title" content="Flows · SlopWorld docs">' in text
    assert '<meta name="description" content="Say &quot;hi&quot;.">' in text
    assert '<meta property="og:url" content="https://slopworld.space/docs/workspace/flows">' in text
    assert '<meta property="og:image" content="https://slopworld.space/previews/workspace.png">' in text
    assert '<link rel="canonical" href="https://slopworld.space/docs/">' in front.read_text()
    assert PLACEHOLDER in missing.read_text()


def test_a_section_without_a_picture_fails_the_build(tmp_path: Path) -> None:
    (tmp_path / 'games').mkdir()
    (tmp_path / 'games/chess.html').write_text(page('<h1>Chess</h1>'))
    with pytest.raises(ValueError, match='generate-previews'):
        fill(tmp_path, {'workspace'})
