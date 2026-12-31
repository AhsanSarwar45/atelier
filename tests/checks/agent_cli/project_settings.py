"""Run with python3 -BS tests/checks/agent_cli/project_settings.py --all after building."""
import json
from pathlib import Path
import subprocess
import sys

from check import CLI, ROOT, execute, offline
from sandbox import sandbox


if not __debug__:
    raise RuntimeError('Python assertions are required')


def read(s, project=None):
    return s.api(f'/api/projects/{project or s.project_id}/settings')


def invoke(s, args, data=None, *, cwd=None):
    return subprocess.run([CLI, 'project', *args], cwd=cwd or s.project, env=s.env,
                          input=json.dumps(data) if data is not None else '',
                          text=True, capture_output=True, timeout=4)


def patch(s, data, *args):
    return execute(s, ['project', 'set', *args], data)


def changes(summary):
    return {'manifest': {'project': {'summary': summary}}}


def register(s):
    root = s.root / 'second'
    root.mkdir()
    subprocess.run(['git', 'init', '-q'], cwd=root, env=s.env, check=True)
    return execute(s, ['project', 'register', str(root), '--name', 'Other'])['id']


def worker(s):
    account = ['--provider', s.provider, '--account', s.account]
    execute(s, ['worker', 'enable', *account])
    return execute(s, ['worker', 'start', '--title', 'Settings', *account,
                       '--text', 'Read the project summary.'])['id']


def check_write(s, case):
    before = read(s)
    if case == 'standalone-target':
        root = s.root / 'standalone'
        subprocess.run(['git', 'init', '-q', str(root)], env=s.env, check=True)
        target = s.api('/api/projects', {'name': 'Other', 'path': str(root)})['id']
        initial = read(s, target)
        s.env.pop('ATELIER_CHAT_SESSION_ID')
        result = invoke(s, ['set', 'missing-id'], changes('Wrong project'), cwd=root)
        assert result.returncode and read(s, target) == initial, 'Unknown ID wrote to the current project'
        result = invoke(s, ['set', target], changes('Other project'))
        assert result.returncode == 0, result.stderr
        shown = json.loads(invoke(s, ['show', target, '--json']).stdout)
        assert shown['settings'] == read(s, target)
        assert shown['summary'] == 'Other project' and read(s) == before
    elif case == 'missing-folder':
        target = register(s)
        (s.root / 'second').rename(s.root / 'moved')
        for verb, archived in [('archive', True), ('restore', False)]:
            changed = execute(s, ['project', verb, target])
            assert changed['archived'] == archived
            assert execute(s, ['project', 'show', target])['archived'] == archived
    elif case == 'stdin':
        result = invoke(s, ['set'], changes('New summary'))
        assert result.returncode == 0, result.stderr
        assert read(s)['manifest']['project']['summary'] == 'New summary'
    elif case == 'file':
        source = s.root / 'settings.json'
        source.write_text(json.dumps({'instructions': 'Run checks.'}))
        result = invoke(s, ['set', '--input', str(source), '--json'])
        assert result.returncode == 0, result.stderr
        assert json.loads(result.stdout) and read(s)['instructions'] == 'Run checks.'
    elif case == 'explicit':
        target = register(s)
        patch(s, changes('Second project'), target)
        assert read(s, target)['manifest']['project']['summary'] == 'Second project'
        assert read(s) == before
    elif case == 'rename':
        patch(s, {'manifest': {'project': {'display_name': 'Autumn'}}})
        assert execute(s, 'project show')['name'] == 'Autumn'
    elif case == 'nested':
        tasks = {'test_command': 'npm test', 'visual_files': ['.tsx'], 'harness': ['Cargo.toml']}
        patch(s, {'instructions': 'Keep this', 'manifest': {'tasks': tasks}})
        patch(s, {'manifest': {'tasks': {'visual_files': ['.vue']}}})
        saved = read(s)
        assert saved['manifest']['tasks'] == {**tasks, 'visual_files': ['.vue']}
        assert saved['instructions'] == 'Keep this'
    elif case == 'clear':
        patch(s, {'instructions': 'Run checks', 'manifest': {'tasks': {'test_command': 'npm test'}}})
        patch(s, {'instructions': None, 'manifest': {'tasks': {'test_command': None}}})
        saved = read(s)
        assert not saved['instructions'] and not saved['manifest'].get('tasks', {}).get('test_command')
    elif case == 'chat-name':
        parts = [{'kind': 'text', 'text': 'Review '}, {'kind': 'title'}]
        patch(s, {'manifest': {'chat_name': {'parts': parts}}})
        assert execute(s, 'project name-preview --title Apples')['name'] == 'Review Apples'
    elif case == 'roundtrip':
        for value in ['Green hills', 'Δέντρο 🌱', 'A "quoted" summary', '']:
            patch(s, changes(value))
            shown = execute(s, 'project show')
            assert shown['summary'] == value
            assert shown['settings'] == read(s)
            patch(s, shown['settings'])
            assert read(s) == shown['settings']
    elif case == 'worktree':
        tree = Path(execute(s, 'worktree create --branch plums')['path'])
        result = invoke(s, ['set'], changes('Shared'), cwd=tree)
        assert result.returncode == 0, result.stderr
        assert read(s)['manifest']['project']['summary'] == 'Shared'
        assert not (tree / '.atelier/project.toml').exists()
    elif case == 'import':
        root = s.root / 'legacy'
        folder = root / '.atelier'
        folder.mkdir(parents=True)
        subprocess.run(['git', 'init', '-q'], cwd=root, env=s.env, check=True)
        old = folder / 'project.toml'
        old.write_text('schema_version = 1\n[project]\ndisplay_name = "Legacy"\nsummary = "Original"\n')
        target = execute(s, ['project', 'register', str(root)])['id']
        initial = read(s, target)
        assert initial['manifest']['project']['summary'] == 'Original'
        assert Path(initial['path']).is_relative_to(s.root / 'data/atelier/projects')
        folder.mkdir(exist_ok=True)
        old.write_text('schema_version = 1\n[project]\ndisplay_name = "Ignored"\n')
        assert read(s, target) == initial
        patch(s, changes('Updated'), target)
        assert read(s, target)['manifest']['project']['summary'] == 'Updated'
        assert 'Ignored' in old.read_text() and 'Updated' not in old.read_text()
    elif case.startswith('invalid-'):
        field, change = {
            'invalid-key': ('test_comand', {'manifest': {'tasks': {'test_comand': 'npm test'}}}),
            'invalid-clear': ('test_comand', {'manifest': {'tasks': {'test_comand': None}}}),
            'invalid-list': ('visual_file', {'manifest': {'tasks': {'visual_file': []}}}),
            'invalid-section': ('task', {'manifest': {'task': {}}}),
            'invalid-location': ('storage', {'storage': 'repository'}),
            'invalid-name': ('display_name', {'manifest': {'project': {'display_name': ' '}}}),
        }[case]
        result = invoke(s, ['set', '--json'], {**change, 'instructions': 'Must not persist'})
        assert result.returncode and field in result.stderr + result.stdout
        assert read(s) == before
    elif case.startswith('deny-') or case == 'worker-scope':
        child = worker(s)
        target = register(s) if case == 'worker-scope' else s.project_id
        saved = read(s, target)
        if case.startswith('deny-'):
            permission = 'project.manage' if case == 'deny-plain' else case.removeprefix('deny-')
            execute(s, f'permissions set --chat {child} --deny {permission}')
        s.env['ATELIER_CHAT_SESSION_ID'] = child
        args = ['set', target] if case == 'worker-scope' else ['set']
        if case != 'deny-plain':
            args.append('--json')
        result = invoke(s, args, changes('Unauthorized'))
        assert result.returncode and 'denied' in (result.stdout + result.stderr).lower()
        assert read(s, target) == saved
    else:
        raise ValueError(case)


def check(case):
    assert CLI.is_file(), 'Build the local Atelier CLI before running project settings checks'
    catalog = {c['path']: c for c in json.loads(offline('commands', '--json'))}
    if case.startswith('obsolete-'):
        path = 'project ' + case.removeprefix('obsolete-')
        assert path not in catalog, f'Still advertised: {path}'
        assert 'atelier ' + path not in offline('project', '--help')
    elif case.startswith('flag-'):
        verb = case.removeprefix('flag-')
        assert '--storage' not in offline('project', verb, '--help'), f'Storage flag in {verb} help'
        with sandbox(CLI) as s:
            root = s.root / 'unused'
            root.mkdir()
            result = invoke(s, [verb, str(root), '--storage', 'repository', '--json'])
            assert result.returncode and 'storage' in result.stdout + result.stderr
            assert str(root) not in json.dumps(execute(s, 'project list'))
    elif case == 'controls':
        controls = json.loads(offline('app', 'controls', '--json'))
        actions = [a for c in controls for a in c['actions'] if a['actor'] == 'agent']
        assert any(a['command'].startswith('atelier project set') and
                   a.get('verify', '').startswith('atelier project show') for a in actions), 'Missing project set control'
        for action in actions:
            assert not action['command'].startswith(('atelier project edit', 'atelier project storage', 'atelier project migrate'))
    elif case == 'inventories':
        for file in ('atelier-commands.generated.ts', 'capabilities.generated.json'):
            text = (ROOT / 'src/workbench' / file).read_text()
            assert 'project set' in text and 'project migrate' not in text, f'Stale project actions in {file}'
            assert 'project storage' not in text and 'project edit' not in text and '--storage' not in text
    elif case == 'coverage':
        checks = Path(__file__).with_name('check.py')
        plan = json.loads(subprocess.check_output([sys.executable, '-BS', checks, '--plan'],
                                                  cwd=ROOT, timeout=4))['plan']
        names = {check['name'] for item in plan['criteria'] for check in item['checks']}
        assert {'project-set', 'ui-project-set'} <= names, 'Missing project set acceptance checks'
        assert not names.intersection({'project-edit', 'ui-project-edit', 'ui-project-storage',
                                       'ui-project-migrate', 'setting-project-project-storage'})
        for name in ('project-set', 'ui-project-set'):
            subprocess.run([sys.executable, '-BS', checks, name], cwd=ROOT, check=True, timeout=6)
    elif case == 'guide':
        with sandbox(CLI) as s:
            def skill(*args):
                return subprocess.check_output([CLI, 'tool', 'skills', *args], cwd=s.project, env=s.env,
                                               text=True, timeout=4)
            rev = json.loads(skill('list'))['revision']
            guide = skill('read', rev, 'atelier-projects')
            assert 'atelier project set' in guide and 'manifest' in guide, 'Missing project set instructions'
            assert 'references/project.md' in guide
            page = skill('read', rev, 'atelier-projects', 'references/project.md')
            assert 'atelier project set' in page and '--input' in page
            assert not any(word in guide + page for word in
                           ('project storage', 'project migrate', 'project edit', '--storage'))
    elif case == 'schema':
        with sandbox(CLI) as s:
            fields = json.dumps(execute(s, 'settings list'))
            assert 'project.summary' in fields
            assert 'project.storage' not in fields, 'Still advertising project.storage'
    elif case in ('init', 'register'):
        with sandbox(CLI) as s:
            root = s.root / 'new'
            root.mkdir()
            target = execute(s, ['project', case, str(root), '--summary', 'Fresh'])['id']
            saved = read(s, target)
            assert 'storage' not in saved, 'Settings still return a storage selector'
            assert Path(saved['path']).is_relative_to(s.root / 'data/atelier/projects')
            assert saved['manifest']['project']['summary'] == 'Fresh'
            assert not (root / '.atelier').exists()
    else:
        assert 'project set' in catalog, f'Missing project set for {case}'
        assert catalog['project set']['audience'] == 'agent'
        with sandbox(CLI) as s:
            check_write(s, case)


CASES = (
    'obsolete-edit', 'obsolete-storage', 'obsolete-migrate', 'flag-init', 'flag-register',
    'controls', 'inventories', 'coverage', 'guide', 'schema', 'init', 'register',
    'stdin', 'file', 'explicit', 'standalone-target', 'missing-folder', 'rename', 'nested', 'clear', 'chat-name',
    'roundtrip', 'worktree', 'import', 'invalid-key', 'invalid-clear', 'invalid-list',
    'invalid-section', 'invalid-location', 'invalid-name', 'deny-project.manage',
    'deny-file.write', 'deny-settings.project', 'deny-plain', 'worker-scope',
)


if __name__ == '__main__':
    for name in CASES if sys.argv[1:] in ([], ['--all']) else sys.argv[1:]:
        check(name)
        print('PASS', name)
