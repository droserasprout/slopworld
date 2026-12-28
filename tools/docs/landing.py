"""Put the version in the footer of the built landing page."""

from pathlib import Path

from tools import ROOT
from tools.version.metadata import package_version

PLACEHOLDER = '>Releases</a>'


def fill(page: Path, version: str) -> None:
    text = page.read_text(encoding='utf-8')
    if text.count(PLACEHOLDER) != 1:
        raise ValueError(f'{page}: expected one Releases link in the footer')
    page.write_text(text.replace(PLACEHOLDER, f'>v{version}</a>'), encoding='utf-8')


def main() -> None:
    fill(ROOT / 'docs/site/index.html', package_version())


if __name__ == '__main__':
    main()
