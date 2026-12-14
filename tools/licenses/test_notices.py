"""Protect the third-party notices file and the license allow-list shared with cargo-deny."""

from pathlib import Path

import pytest

from tools import ROOT
from tools.licenses import client_attributions
from tools.licenses import notices


def test_license_files_are_found_by_name_and_declared_path(tmp_path: Path) -> None:
    for name in ('LICENSE-MIT', 'licence.txt', 'COPYING', 'NOTICE', 'UNLICENSE', 'README.md', 'src.rs'):
        (tmp_path / name).write_text(name)
    (tmp_path / 'legal').mkdir()
    (tmp_path / 'legal/terms.txt').write_text('declared')
    found = notices.license_texts(tmp_path, 'legal/terms.txt')
    assert [name for name, _ in found] == ['COPYING', 'LICENSE-MIT', 'NOTICE', 'UNLICENSE', 'terms.txt', 'licence.txt']


def test_identical_texts_are_printed_once_and_every_component_points_at_them() -> None:
    apache = 'Apache License\nVersion 2.0\n'
    rendered = notices.render(
        'slopd',
        [
            (
                'Rust crates',
                [
                    notices.Entry('a', '1.0.0', 'MIT OR Apache-2.0', 'https://a', [('LICENSE-APACHE', apache)]),
                    notices.Entry('b', '2.0.0', 'Apache-2.0', 'https://b', [('LICENSE', apache + '\n')]),
                    notices.Entry('c', '3.0.0', 'MPL-2.0', 'https://c'),
                ],
            )
        ],
    )
    assert rendered.count('Apache License') == 1
    assert 'a 1.0.0: MIT OR Apache-2.0  [1]\n    https://a\n' in rendered
    assert 'b 2.0.0: Apache-2.0  [1]\n' in rendered
    # A crate without license files still names its license and where its source is.
    assert 'c 3.0.0: MPL-2.0\n    https://c\n' in rendered
    assert '[1] Used by:\n    a 1.0.0 (LICENSE-APACHE)\n    b 2.0.0 (LICENSE)\n' in rendered


def test_every_shipped_asset_has_a_vendored_license_file() -> None:
    for asset in client_attributions.manual_components()['assets']:
        assert (ROOT / asset['license_file']).is_file(), asset['name']


@pytest.mark.parametrize(
    'expression,allowed',
    [
        ('MIT', True),
        ('MIT OR Apache-2.0', True),
        ('Apache-2.0/MIT', True),
        ('(Apache-2.0 AND BSD-3-Clause)', True),
        ('Apache-2.0 WITH LLVM-exception OR GPL-2.0', True),
        ('GPL-3.0-only OR MIT', True),
        ('GPL-3.0-only', False),
        ('MIT AND AGPL-3.0-only', False),
        ('(MIT OR Apache-2.0) AND GPL-2.0-only', False),
        ('GPL-2.0-only WITH Classpath-exception-2.0', False),
    ],
)
def test_license_expressions_are_checked_against_the_deny_allow_list(expression: str, allowed: bool) -> None:
    assert client_attributions.license_allowed(expression, client_attributions.allowed_licenses()) is allowed
