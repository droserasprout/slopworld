"""The sidecar seccomp profile adds only what nested Bubblewrap and pasta need."""

import json
from pathlib import Path

import pytest

PROFILE = json.loads(Path(__file__).with_name('seccomp.json').read_text())


def unconditional_allows():
    return {
        name
        for rule in PROFILE['syscalls']
        if rule['action'] == 'SCMP_ACT_ALLOW'
        and not rule.get('args')
        and not rule.get('includes')
        and not rule.get('excludes')
        for name in rule['names']
    }


@pytest.mark.parametrize('name', ['keyctl', 'add_key', 'request_key'])
def test_the_kernel_keyring_stays_blocked(name):
    assert name not in unconditional_allows()


@pytest.mark.parametrize(
    ('name', 'capability'),
    [
        ('bpf', 'CAP_BPF'),
        ('perf_event_open', 'CAP_PERFMON'),
        ('init_module', 'CAP_SYS_MODULE'),
        ('finit_module', 'CAP_SYS_MODULE'),
        ('open_by_handle_at', 'CAP_DAC_READ_SEARCH'),
    ],
)
def test_privileged_syscalls_need_capabilities_the_container_drops(name, capability):
    # compose.yaml drops every capability these rules would require.
    assert name not in unconditional_allows()
    compose = (Path(__file__).with_name('compose.yaml')).read_text()
    assert 'cap_drop: [ALL]' in compose
    assert capability.removeprefix('CAP_') not in compose.split('cap_add:', 1)[1].split('\n', 1)[0]
