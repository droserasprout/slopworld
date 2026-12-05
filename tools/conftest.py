"""Keep tool tests independent of the developer's git configuration."""

from pathlib import Path

import pytest


@pytest.fixture(autouse=True)
def isolated_git(tmp_path_factory: pytest.TempPathFactory, monkeypatch: pytest.MonkeyPatch) -> None:
    # Fixture repositories must not inherit signing, hooks or identity from the host:
    # `tag.gpgsign` alone makes every `git tag` fail without a signing agent.
    config = Path(tmp_path_factory.mktemp('git')) / 'config'
    config.write_text('')
    monkeypatch.setenv('GIT_CONFIG_GLOBAL', str(config))
    monkeypatch.setenv('GIT_CONFIG_NOSYSTEM', '1')
    for role in ('AUTHOR', 'COMMITTER'):
        monkeypatch.setenv(f'GIT_{role}_NAME', 'Tool tests')
        monkeypatch.setenv(f'GIT_{role}_EMAIL', 'tools@example.test')
