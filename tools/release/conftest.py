"""Keep packaging tests off the real dependency graphs."""

import pytest

from tools.release import staging

NOTICES = 'third-party notices fixture\n'


@pytest.fixture(autouse=True)
def notices_fixture(monkeypatch: pytest.MonkeyPatch) -> None:
    # The real notices read cargo metadata and web/node_modules (tools/licenses/notices.py).
    monkeypatch.setattr(staging, 'third_party_notices', lambda product: NOTICES)
