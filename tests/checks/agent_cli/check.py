"""One CLI acceptance test per invocation. --plan prints their Atelier task."""
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

if not __debug__:
    raise RuntimeError('Python assertions are required for these checks')

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
CLI = ROOT / 'server/target/debug/atelier'
ITEMS = {}
CASES = {}
BASE = 'tests/checks/agent_cli/'
DEFAULT = 'A disposable project with two fixture providers and a parent chat'
REQUIREMENTS = {'edge-cases': 'Tests cover errors and edge cases, not just the main path',
                'docs-updated': 'Docs are updated where the feature changes how something is used'}


def item(key, text):
    assert key not in ITEMS
    ITEMS[key] = dict(id=key, text=text, checks=[])


def case(group, name, given, when, then, run, *, command=None, kind='test'):
    """Check the published command first, then exercise its behaviour on a private stack."""
    assert name not in CASES and re.fullmatch('[a-z0-9-]{1,64}', name), name
    CASES[name] = (command, run)
    ITEMS[group]['checks'].append(dict(
        name=name, kind=kind, command=f'python3 -BS {BASE}check.py {name}',
        given=given, when=when, then=then, red=f'MISSING {name} ' + re.escape(command or 'contract').replace(r'\ ', ' '),
        files=[BASE + p for p in ('check.py', 'agents.py', 'operations.py', 'coverage.py', 'recovery.py', 'sandbox.py')]
              + ['tests/fixtures/acp-adapters/claude-acp'],
        timeout_s=12))


def live(group, name, command, when, then, run, given=DEFAULT):
    case(group, name, given, when, then, run, command=command)


def offline(*args):
    # Only local metadata commands. Never run an operation on the installed app.
    from shutil import which
    program = CLI if CLI.exists() else which('atelier')
    assert program, 'Atelier CLI required'
    out = subprocess.run([str(program), *args], env={'PATH': os.environ['PATH']},
                         capture_output=True, text=True, timeout=3, check=True)
    return out.stdout


def missing(detail):
    raise AssertionError(f'MISSING {sys.argv[1]} contract {detail}')


def need(condition, reason):
    if not condition:
        missing(reason)


def execute(s, words, data=None, fail=None):
    args = shlex.split(words) if isinstance(words, str) else words
    p = subprocess.run([str(CLI), *args, '--json'], env=s.env, cwd=s.project, text=True,
                       capture_output=True, timeout=4, input=json.dumps(data) if data is not None else '')
    assert 'test-secret-' not in p.stdout + p.stderr, 'Leaked provider credential'
    assert (p.returncode != 0) == bool(fail), (args, p.returncode, p.stderr, p.stdout[:500])
    result = json.loads(p.stdout or p.stderr)
    if fail:
        assert result['code'] == fail, result
    return result


def field(obj, path):
    for part in path.split('.'):
        obj = obj[int(part)] if isinstance(obj, list) else obj[part]
    return obj


def eq(actual, expected):
    assert type(actual) is type(expected) and actual == expected, (actual, expected)


def populated(value):
    assert value is not None and value != '' and value != [] and value != {}, value


def row(rows, **values):
    hits = [r for r in rows if all(r.get(k) == v for k, v in values.items())]
    assert len(hits) == 1, (values, rows)
    return hits[0]


def plan():
    return dict(type='feature', title='Give agents full control of Atelier through the CLI',
        why='Agents need to choose a usable account, start and manage chats and workers, change settings and recover from failures without asking the user to operate Atelier.',
        plan=dict(outcome='Every UI value and operation has a discoverable CLI equivalent with the same permissions and verified results. Agents handle routine work autonomously and resume after any required personal authentication.',
                  criteria=[v for k, v in ITEMS.items() if k not in REQUIREMENTS],
                  requirements=[ITEMS[k] for k in REQUIREMENTS]))


def test(name):
    command, run = CASES[name]
    if not command:
        run()
    else:
        catalog = {r['path']: r for r in json.loads(offline('commands', '--json'))}
        if command not in catalog or catalog[command]['audience'] != 'agent':
            raise AssertionError(f'MISSING {name} {command} in agent commands')
        assert CLI.is_file(), 'Build the worktree server binary before running the live checks'
        from sandbox import sandbox
        with sandbox(CLI) as s:
            run(s)
    print(f'PASS {name}')


if __name__ == '__main__':
    sys.modules['check'] = sys.modules[__name__]
    for key, text in REQUIREMENTS.items():
        item(key, text)
    import agents
    import operations
    import recovery
    import coverage

    if sys.argv[1] == '--plan':
        print(json.dumps(plan(), ensure_ascii=False))
    else:
        test(sys.argv[1])
