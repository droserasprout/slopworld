"""The built landing page names the version it was built from."""

from pathlib import Path

import pytest

from tools import ROOT
from tools.docs.landing import fill


def test_the_footer_shows_the_version(tmp_path: Path) -> None:
    page = tmp_path / 'index.html'
    page.write_text((ROOT / 'site/index.html').read_text(encoding='utf-8'), encoding='utf-8')
    fill(page, '1.2.3')
    assert '/releases">v1.2.3</a>' in page.read_text(encoding='utf-8')
    with pytest.raises(ValueError, match='Releases'):
        fill(page, '1.2.3')
