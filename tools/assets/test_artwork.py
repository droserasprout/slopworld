"""Protect alpha conversion and geometry using synthetic pixels, without font backends."""

from pathlib import Path

import numpy as np
import pytest
from PIL import Image

from tools.assets.artwork import fit
from tools.assets.artwork import save_png


def test_fitted_ink_is_centered_within_its_margin() -> None:
    pixels = np.zeros((12, 8, 4), dtype=np.uint8)
    pixels[0:10, 0:3] = [20, 80, 200, 180]
    original = fit(Image.fromarray(pixels), 32, margin=2, breathe=1.08)
    bounds = original.getchannel('A').getbbox()
    assert bounds is not None
    left, top, right, bottom = bounds
    assert abs(left - (32 - right)) <= 1
    assert abs(top - (32 - bottom)) <= 1
    assert top >= 2 and bottom <= 30


def test_single_pixel_ink_survives_and_empty_artwork_fails() -> None:
    image = Image.new('RGBA', (3, 3))
    image.putpixel((0, 0), (255, 255, 255, 255))
    assert fit(image, 16).getchannel('A').getbbox() == (0, 0, 16, 16)
    with pytest.raises(ValueError, match='no visible ink'):
        fit(Image.new('RGBA', (3, 3)), 16)


def test_identical_png_publication_preserves_mtime(tmp_path: Path) -> None:
    path = tmp_path / 'icon.png'
    image = Image.new('RGBA', (2, 2), 'white')
    save_png(image, path)
    before = path.stat().st_mtime_ns
    save_png(image, path)
    assert path.stat().st_mtime_ns == before
