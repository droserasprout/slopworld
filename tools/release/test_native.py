"""Native CLI validates inputs and stops before packaging on build failures."""

import platform
import subprocess
from pathlib import Path
from unittest.mock import call
from unittest.mock import patch

import pytest

from tools import ROOT
from tools.release import arch
from tools.release import debian
from tools.release import fedora
from tools.release import native
from tools.release import staging


@pytest.mark.parametrize('distribution', ['arch', 'debian', 'fedora'])
@pytest.mark.parametrize('failure', ['probe', 'build', None])
def test_local_build_precedes_packaging(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, distribution: str, failure: str | None
) -> None:
    monkeypatch.setattr('sys.argv', ['native', distribution])
    monkeypatch.setenv('JUST_CMD', 'just')
    monkeypatch.setenv('VERSION', '1.0.0')
    monkeypatch.setenv('ARCH_DIR', str(tmp_path))
    monkeypatch.setenv('DEB_DIR', str(tmp_path))
    monkeypatch.setenv('RPM_DIR', str(tmp_path))
    monkeypatch.setattr(platform, 'machine', lambda: 'x86_64')
    commands = []
    environments: list[dict[str, str] | None] = []

    def run(arguments: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        commands.append(arguments)
        environments.append(kwargs.get('env'))  # type: ignore[arg-type]
        if (failure == 'probe' and '--version' in arguments) or (failure == 'build' and arguments[0] == 'just'):
            raise subprocess.CalledProcessError(1, arguments)
        return subprocess.CompletedProcess(arguments, 0, 'amd64\n' if arguments[0] == 'dpkg' else 'revision\n')

    packager = {'arch': arch, 'debian': debian, 'fedora': fedora}[distribution]
    bundle = tmp_path / 'web'
    with (
        patch.object(native, 'run', side_effect=run),
        patch.object(staging, 'build_web_bundle', return_value=bundle) as build_bundle,
        patch.object(packager, 'package') as package,
    ):
        if failure:
            with pytest.raises(subprocess.CalledProcessError):
                native.main()
            package.assert_not_called()
        else:
            native.main()
            assert commands[-1] == ['just', 'BUILD=release', 'VERSION=1.0.0', 'daemon-build']
            # slopd embeds the freshly built client, never a checkout's web/dist.
            build_bundle.assert_called_once_with(ROOT, '1.0.0')
            assert (environments[-1] or {}).get('SLOPWORLD_DIST') == str(bundle)
            assert package.call_args_list == [
                call(tmp_path, 'revision', '1.0.0', 'amd64' if distribution == 'debian' else 'x86_64', product=product)
                for product in ('slopd', 'slopctl')
            ]


@pytest.mark.parametrize('distribution', ['arch', 'debian', 'fedora'])
def test_stage_only_uses_supplied_inputs_without_building(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, distribution: str
) -> None:
    monkeypatch.setattr(
        'sys.argv',
        [
            'native',
            distribution,
            '--stage-only',
            '--binary-dir',
            str(tmp_path),
            '--output',
            str(tmp_path),
            '--revision',
            'revision',
            '--version',
            '1.0.0',
        ],
    )
    monkeypatch.setattr(platform, 'machine', lambda: 'x86_64')
    packager = {'arch': arch, 'debian': debian, 'fedora': fedora}[distribution]
    with (
        patch.object(native, 'run', return_value=subprocess.CompletedProcess([], 0, 'amd64\n')) as run,
        patch.object(packager, 'package') as package,
    ):
        native.main()
        assert all(call.args[0] == ['dpkg', '--print-architecture'] for call in run.call_args_list)
        assert package.call_args_list == [
            call(
                tmp_path,
                'revision',
                '1.0.0',
                'amd64' if distribution == 'debian' else 'x86_64',
                tmp_path,
                product=product,
            )
            for product in ('slopd', 'slopctl')
        ]
