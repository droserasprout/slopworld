"""Exercise image CI version selection without building or publishing containers."""

import os
from pathlib import Path

import pytest
import yaml

from tools import ROOT
from tools.utils import run
from tools.version.metadata import TAG_GLOB


@pytest.mark.parametrize(
    'ref, event, release_tag, expected',
    [
        ('refs/heads/main', 'push', '', None),
        ('refs/tags/v0.0.1', 'push', '', '0.0.1'),
        ('refs/tags/1.2.3', 'push', '', None),
        ('refs/tags/v1.2.3', 'push', '', '1.2.3'),
        ('refs/tags/v01.2.3', 'push', '', None),
        ('refs/tags/vnext', 'push', '', None),
        ('refs/heads/main', 'workflow_dispatch', 'v0.0.5', '0.0.5'),
        ('refs/heads/main', 'workflow_dispatch', 'v999.0.0', None),
        ('refs/heads/main', 'workflow_dispatch', 'invalid', None),
        ('refs/heads/other', 'workflow_dispatch', 'v0.0.5', None),
    ],
)
@pytest.mark.parametrize('main_ahead', [False, True])
def test_image_tags_and_embedded_version_agree(
    tmp_path: Path, ref: str, event: str, release_tag: str, expected: str | None, main_ahead: bool
) -> None:
    workflow = yaml.safe_load((ROOT / '.github/workflows/image.yml').read_text())
    prepare = workflow['jobs']['prepare']
    steps = prepare['steps']
    script = next(step['run'] for step in steps if step.get('id') == 'image')
    output = tmp_path / 'output'
    run(['git', 'init', '--quiet', str(tmp_path)])
    run(
        [
            'git',
            '-c',
            'user.name=Test',
            '-c',
            'user.email=test@example.com',
            'commit',
            '--quiet',
            '--allow-empty',
            '-m',
            'release',
        ],
        cwd=tmp_path,
    )
    run(['git', 'tag', 'v0.0.5'], cwd=tmp_path)
    if main_ahead:
        run(
            [
                'git',
                '-c',
                'user.name=Test',
                '-c',
                'user.email=test@example.com',
                'commit',
                '--quiet',
                '--allow-empty',
                '-m',
                'after release',
            ],
            cwd=tmp_path,
        )
        if event == 'workflow_dispatch':
            expected = None
    commit = run(['git', 'rev-parse', 'HEAD'], cwd=tmp_path, capture_output=True, text=True).stdout.strip()
    environment = os.environ | {
        'PYTHONPATH': str(ROOT),
        'OWNER': 'TestOwner',
        'GITHUB_REF': ref,
        'GITHUB_EVENT_NAME': event,
        'RELEASE_TAG': release_tag,
        'GITHUB_REF_NAME': ref.rsplit('/', 1)[-1],
        'GITHUB_SHA': commit,
        'GITHUB_OUTPUT': str(output),
    }
    result = run(['bash', '-euc', script], cwd=tmp_path, env=environment, check=False)
    if expected is None:
        assert result.returncode != 0
        assert not output.exists()
        return
    assert result.returncode == 0
    metadata = output.read_text()
    assert f'version={expected}\n' in metadata
    assert 'image=ghcr.io/testowner/slopworld\n' in metadata
    assert prepare['outputs'] == {
        'image': '${{ steps.image.outputs.image }}',
        'version': '${{ steps.image.outputs.version }}',
    }
    publish = workflow['jobs']['publish']
    assert publish['needs'] == 'prepare'
    assert publish['uses'].startswith('docker/github-builder/.github/workflows/build.yml@')
    assert publish['with']['sign'] == 'true'
    build = publish['with']
    assert build['meta-images'] == '${{ needs.prepare.outputs.image }}'
    assert build['meta-tags'].splitlines() == [
        'type=raw,value=sha-${{ github.sha }}',
        'type=raw,value=${{ needs.prepare.outputs.version }}',
        "type=raw,value=latest,enable=${{ github.event_name != 'workflow_dispatch' }}",
    ]
    assert build['meta-flavor'] == 'latest=false'
    assert 'SLOPWORLD_BUILD_VERSION=${{ needs.prepare.outputs.version }}' in build['build-args']
    assert 'org.opencontainers.image.version=${{ needs.prepare.outputs.version }}' in build['labels']


def test_image_builds_are_coordinated_by_release_or_explicit_dispatch() -> None:
    # BaseLoader preserves the YAML key "on" instead of treating it as a boolean.
    workflow = yaml.load((ROOT / '.github/workflows/image.yml').read_text(), Loader=yaml.BaseLoader)
    assert set(workflow['on']) == {'workflow_call', 'workflow_dispatch'}
    assert workflow['on']['workflow_dispatch']['inputs']['release_tag']['required'] == 'true'


def test_release_workflow_owns_tag_tests() -> None:
    workflow = yaml.load((ROOT / '.github/workflows/test.yml').read_text(), Loader=yaml.BaseLoader)
    assert 'tags' not in workflow['on']['push']
    release = yaml.load((ROOT / '.github/workflows/release.yml').read_text(), Loader=yaml.BaseLoader)
    assert release['on']['push']['tags'] == [TAG_GLOB]
    assert release['jobs']['test']['uses'] == './.github/workflows/test.yml'


@pytest.mark.parametrize('name, first', [('test', 'revision'), ('docs', 'publish'), ('audit', 'advisories')])
def test_fork_pull_requests_run_once_without_secrets_or_write_access(name: str, first: str) -> None:
    workflow = yaml.load((ROOT / f'.github/workflows/{name}.yml').read_text(), Loader=yaml.BaseLoader)
    triggers = workflow['on']
    filters = {key: value for key, value in triggers['push'].items() if key != 'branches'}
    assert triggers['pull_request'] == filters, 'a pull request runs for the same paths as a push'
    # A branch of this repository has run on its push; its pull request skips every job.
    assert workflow['jobs'][first]['if'] == (
        "github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name != github.repository"
    )
    for job, definition in workflow['jobs'].items():
        assert job == first or definition['needs'] == first
        assert 'permissions' not in definition
        for step in definition['steps']:
            if 'secrets.' in str(step):
                assert "github.event_name != 'pull_request' &&" in step['if']
    assert workflow['permissions'] == {'contents': 'read'}


def test_no_workflow_runs_fork_code_with_repository_access() -> None:
    for path in (ROOT / '.github/workflows').glob('*.yml'):
        workflow = yaml.load(path.read_text(), Loader=yaml.BaseLoader)
        assert 'pull_request_target' not in workflow['on'], path.name
        if 'pull_request' in workflow['on']:
            assert path.stem in {'test', 'docs', 'audit'}, path.name
