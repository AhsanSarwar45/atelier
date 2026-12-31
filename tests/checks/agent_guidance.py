"""Acceptance checks for the instructions agents receive and the guides they can load.

Run python3 -BS tests/checks/agent_guidance.py --all after building the CLI.
The CLI metadata calls run with a blank home. The policy
checks capture requests at the provider boundary in an isolated workbench.
"""
import json
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CLI = ROOT / 'server/target/debug/atelier'
SKILLS = ROOT / 'machinery/skills'
PATH = str(Path(__file__).resolve().relative_to(ROOT))
RUN = f'python3 -BS {PATH}'
if not __debug__:
    raise RuntimeError('Python assertions are required')


class Library:
    """Inspect exactly what a new chat can read, including pinned resources."""

    def __init__(self, scratch, sift=True):
        self.cwd = Path(scratch)
        self.env = dict(HOME=scratch, TMPDIR=scratch, XDG_DATA_HOME=str(self.cwd / 'data'),
                        XDG_CONFIG_HOME=str(self.cwd / 'config'), XDG_CACHE_HOME=str(self.cwd / 'cache'),
                        PATH='/usr/bin:/bin')
        if sift:
            flag = self.cwd / 'data/atelier/sift/enabled'
            flag.parent.mkdir(parents=True)
            flag.touch()
        self.commands = {c['path']: c for c in json.loads(self.run('commands', '--json'))
                         if c['audience'] == 'agent'}
        snapshot = json.loads(self.run('tool', 'skills', 'list'))
        self.rev = snapshot['revision']
        self.items = {row['item']['id']: row['item'] for row in snapshot['items']
                      if row['state'] == 'available'}

    def run(self, *args, check=True):
        result = subprocess.run([CLI, *args], cwd=self.cwd, env=self.env, text=True,
                                capture_output=True, timeout=3)
        if check:
            assert result.returncode == 0, (args, result.stderr[:250])
        return result.stdout if not result.returncode else result.stderr

    def read(self, guide, *resource):
        return self.run('tool', 'skills', 'read', self.rev, guide, *resource)

    def teaches(self, path, *, pinned=False):
        guide = self.commands[path]['guide']
        item = self.items[guide]
        text = self.read(guide) if pinned else item['content']
        usage = re.compile(r'(?<![\w-])atelier\s+' + re.escape(path) + r'(?![\w-])')
        if usage.search(text):
            return True
        for name, contents in item['resources'].items():
            if name in text and usage.search(contents):
                if not pinned or usage.search(self.read(guide, name)):
                    return True
        return False


# Reconstruct the pre-143 baseline (6f15cb40) from captured provider requests
# at 0ed8102d by removing its 763-byte appended CLI section. Normalize
# only the disposable root to "$TMP". Include the heading, role, task rules,
# descriptions, revision, any notices and everything added outside the library.
# Each pair is (UTF-8 bytes, whitespace-delimited words).
BEFORE = {
    'chat': (16434, 2530),
    'resume': (16434, 2530),
    'orchestrator': (18700, 2957),
    'worker': (16821, 2597),
    'chat-off': (7874, 1166),
    'orchestrator-off': (10107, 1586),
    'worker-off': (8201, 1223),
}


def capture(role):
    sys.path.insert(0, str(HERE / 'agent_cli'))
    import sandbox
    from check import execute
    # A second listener observes input to the fixture. The fixture still
    # receives every request and sends its own responses without modification.
    tap = r"""
require('node:readline').createInterface({input:process.stdin}).on('line', line => {
  const {method, params} = JSON.parse(line);
  const policy = params?._meta?.atelier?.sessionPolicy;
  if (policy) require('node:fs').appendFileSync(process.argv[1] + '.guidance',
      JSON.stringify({method,policy}) + '\n');
});
"""
    original = sandbox.ADAPTER
    sandbox.ADAPTER = original.replace('\n', '\n' + tap, 1)
    try:
        with sandbox.sandbox(CLI) as s:
            def chat(**extra):
                return s.api('/api/workbench/command', dict(type='session.start',
                    projectId=s.project_id, projectPath=str(s.project), provider=s.provider,
                    profileId=s.account, model=s.model, **extra))['id']

            if role.endswith('-off'):
                (s.profile.parents[2] / 'tasks.json').write_text('{"enabled":false}')
            if role == 'resume':
                execute(s, 'chat reload self')
            elif role == 'chat-off':
                chat()
            elif role.startswith(('orchestrator', 'worker')):
                parent = chat(workers={'provider': s.provider, 'profileId': s.account})
                if role.startswith('worker'):
                    chat(parentSessionId=parent)
            path = s.root / 'bin' / (s.provider + '-acp.guidance')
            last = json.loads(path.read_text().splitlines()[-1])
            assert last['method'] in (('session/load', 'session/resume') if role == 'resume'
                                      else ('session/new',)), last['method']
            policy = last['policy'].replace(str(s.root), '$TMP')
            assert policy.count('ATELIER_SESSION_POLICY_V1') == 1
            assert ('# Worker\n' in policy) == role.startswith('worker')
            assert ('# Orchestrator\n' in policy) == role.startswith('orchestrator')
            assert ('# Tasks\n' in policy) == (not role.endswith('-off'))
            assert 'atelier-ledger' in policy and 'atelier-chats' in policy
            return policy
    finally:
        sandbox.ADAPTER = original

# Examples agents need to solve a real task. The skill can refer to another
# Markdown resource, so long as the link survives in the pinned library.
RECIPES = {
    'choose-account': ('account recommend', ('--for external-review', 'signed', 'usage', 'strict')),
    'review': ('review start', ('--base', '--head', 'atelier review result')),
    'chat': ('chat create', ('--provider', '--account', 'atelier chat set')),
    'worker': ('worker start', ('--account', 'atelier worker switch', 'after-turn')),
    'settings': ('settings describe', ('atelier settings get', 'atelier settings set', '--dry-run')),
    'recovery': ('doctor', ('--fix', 'atelier doctor')),
}


def reference(lib, path, added):
    entry = lib.commands[path]
    name = entry['guide']
    item = lib.items[name]
    is_skill = item['kind'] == 'skill'
    assert lib.teaches(path, pinned=is_skill), f'UNTAUGHT atelier {path} in {name}'
    if is_skill:
        assert item['automatic'] and 0 < len(item['description'].encode()) <= 240, name
    if added:
        assert is_skill, f'{path} must be taught on demand'
        if path.split()[0] in {'provider', 'account', 'review', 'git', 'terminal', 'file',
                               'device', 'worker', 'chat', 'workflow', 'project'}:
            assert name != 'atelier-settings', f'{path} is still filed under settings'
    help_text = lib.run(*path.split(), '--help')
    assert 'atelier ' + path in help_text and entry['summary'] in help_text, path
    if is_skill:
        assert name in help_text, (path, name)


def check_lib(lib, key):
    core = lib.items['atelier-presentation']['content']
    if key == 'core-limit':
        size = len(core.encode())
        assert size <= 3732, f'CORE_TOO_LARGE {size} bytes exceeds the 3732-byte limit'
    elif key == 'markdown':
        # The source-of-truth for shared navigation is the built-in Markdown.
        text = (SKILLS / 'atelier/SKILL.md').read_text().split('---', 2)[2].strip()
        assert core == text
        assert 'atelier commands --groups' in core, 'NO_GROUP_INDEX in the main Markdown'
        assert 'atelier app find' in core and '--help' in core
    elif key == 'groups':
        listing = lib.run('commands', '--groups', check=False)
        assert 'unknown command' not in listing, 'NO_GROUP_VIEW ' + listing[:80]
        names = {p.split()[0] for p in lib.commands}
        for name in names:
            assert re.search(r'(?m)^\s*(?:atelier )?' + re.escape(name) + r'\s+\S.{3,}', listing), name
        assert len(listing.encode()) < len(lib.run('commands').encode()) / 4
        assert 'atelier account recommend' not in listing
    elif key == 'all-routes':
        missing = [path for path in lib.commands if not lib.teaches(path)]
        assert not missing, f'GUIDE_GAPS {len(missing)} commands, starting with {missing[:3]}'
    elif key == 'index':
        assert 'atelier commands --groups' in lib.run('--help'), 'GROUP_HELP_MISSING from top-level help'
    elif key == 'client':
        src = (ROOT / 'server/src/workbench/acp/client.rs').read_text()
        assert '## Atelier CLI' not in src, 'INLINE_CLI section in the connection code'
        assert 'atelier account recommend --for external-review' not in src
    elif key == 'guide-doc':
        doc = (ROOT / 'docs/agent-cli.md').read_text()
        assert 'atelier commands --groups' in doc, 'NO_GROUP_EXAMPLE in the CLI guide'
        assert 'atelier app find' in doc and '--help' in doc
    elif key == 'stale-settings':
        text = lib.read('atelier-settings')
        assert 'Change a setting only when the user asks' not in text, 'STALE_HANDOFF in settings'
        assert 'atelier settings describe' in text or re.search(r'references/\S+\.md', text)
    elif key in RECIPES:
        path, terms = RECIPES[key]
        name = lib.commands[path]['guide']
        body = lib.read(name)
        resources = [lib.read(name, r) for r in lib.items[name]['resources'] if r in body and r.endswith('.md')]
        text = ' '.join([body, *resources]).lower()
        missing = [t for t in ('atelier ' + path, *terms) if t not in text]
        assert not missing, f'MISSING_RECIPE {key} in {name} needs {missing}'
    elif key == 'sift-off':
        assert 'atelier-sift' not in lib.items
    elif key == 'search':
        matches = json.loads(lib.run('app', 'find', 'external review', '--json'))
        assert matches[0]['id'] == 'command.account.recommend'
        assert len(matches) < 10
    elif key == 'private':
        assert all(p not in lib.commands for p in ['task approve', 'task reject', 'task merge-approve'])
        assert not any(p.startswith('task approve ') for p in lib.commands)
    else:
        raise ValueError(key)


def check_policy(key):
    if key in BEFORE:
        policy = capture(key)
        size = len(policy.encode()), len(policy.split())
        limit = BEFORE[key]
        print(f'{key} measured {size[0]} bytes and {size[1]} words, baseline {limit}')
        assert all(a < b for a, b in zip(size, limit)), f'PROMPT_TOO_LARGE {key} {size} vs {limit}'
    elif key == 'compact':
        policy = capture('chat')
        detail = [cmd for cmd in ('atelier review start --base', 'account recommend --for external-review',
                                  'atelier settings set KEY VALUE', 'atelier worker set ID') if cmd in policy]
        assert not detail, f'INLINE_EXAMPLES {detail}'
        assert policy.count('atelier commands --groups') == 1
        assert 'atelier app find' in policy and '--help' in policy
    elif key == 'roles':
        assert 'Never just say "continue"' in capture('orchestrator')
        assert 'Done, Left, Blocked, Files changed, Checks run' in capture('worker')
    elif key == 'preserve':
        text = capture('chat')
        for term in ['atelier task propose', 'atelier task start', 'atelier task done',
                     'atelier tool chat who', 'atelier-ledger', 'isolatedContext', 'close_page',
                     'atelier tool chrome down', 'atelier tool present compare']:
            assert term in text, term
    elif key == 'lazy':
        policy = capture('chat')
        with tempfile.TemporaryDirectory(dir=HERE.parent, prefix='.e2e-run-guidance-') as root:
            lib = Library(root, sift=False)
            for name, item in lib.items.items():
                if item['kind'] == 'skill' and item['automatic']:
                    assert name in policy and item['description'] in policy, name
                    assert item['content'] and item['content'] not in policy, name
                    for body in item['resources'].values():
                        assert not body or body not in policy, name
            assert 'atelier-sift' not in policy
    else:
        raise ValueError(key)

# Name each command separately when exporting checks for an Atelier task.
AREAS = {
    'accounts': ('Providers, accounts, usage and independent reviews.', 'account provider usage review'),
    'chats': ('Chats, messages, attachments and context.', 'chat attachment mention context inbox'),
    'workers': ('Workers, subagents and delegation.', 'worker subagent'),
    'settings': ('Settings, overrides, presets and permissions.', 'app settings preset permissions'),
    'projects': ('Projects, worktrees and workspaces.', 'project worktree dashboard'),
    'development': ('Git, files, editor, terminal and processes.', 'git file editor terminal process agent-file'),
    'integrations': ('Connectors, plugins, the marketplace and tools.', 'connector plugin marketplace mcp tool-call'),
    'planning': ('Tasks, grids and workflows.', 'case task grid workflow'),
    'devices': ('Devices, notifications and presentation.', 'device notification presentation artifact'),
    'operations': ('App status, updates, storage, access and recovery.',
                   'commands capabilities history undo status doctor events system update storage remote service sudo'),
    'library': ('Guidance, memory, ledgers, browser tools, search and Sift.', 'library tool memory search sift'),
}


def plan(lib):
    items = {}
    requirements = {'edge-cases': 'Tests cover errors and edge cases, not just the main path',
                    'docs-updated': 'Docs are updated where the feature changes how something is used'}

    def add(group, name, args, given, when, then, red=None, *, capture=False):
        files = [PATH]
        if capture:
            files += ['tests/checks/agent_cli/sandbox.py', 'tests/checks/agent_cli/check.py',
                      'tests/fixtures/acp-adapters/claude-acp']
        check = dict(name=name, command=RUN + ' ' + args, given=given, when=when, then=then,
                     files=files, kind='test' if red else 'characterisation', timeout_s=10)
        if red:
            check['red'] = red
        if name == 'markdown-source':
            check['kind'] = 'structure'
        items[group]['checks'].append(check)

    def item(key, text):
        items[key] = dict(id=key, text=text, checks=[])

    item('size', 'Make the complete prompt smaller than before #143 in bytes and words for each role and task mode.')
    for role, (size, words) in BEFORE.items():
        add('size', 'prompt-' + role, 'policy ' + role, 'Isolated project, role or mode ' + role,
            'Capture the actual provider request and normalize the temporary root',
            f'Fewer than {size} UTF-8 bytes and {words} words, including all appended sections',
            'PROMPT_TOO_LARGE ' + role, capture=True)

    item('navigation', 'Keep shared CLI directions in the built-in Markdown. Show a concise group index on demand.')
    for key, then, red in [
        ('core-limit', 'The main Atelier instructions stay within the existing 3,732-byte limit', 'CORE_TOO_LARGE'),
        ('markdown', 'The loaded Markdown points to group discovery, intent search and command help', 'NO_GROUP_INDEX'),
        ('groups', 'atelier commands --groups lists all agent groups with brief descriptions in under a quarter of the full listing', 'NO_GROUP_VIEW'),
        ('index', 'Top-level help points to the group index', 'GROUP_HELP_MISSING'),
        ('search', 'An external review search still ranks account selection first', None),
    ]:
        add('navigation', key, 'library ' + key, 'The worktree CLI with a clean home',
            'Inspect the built-in navigation and CLI help', then, red)
    add('navigation', 'markdown-source', 'library client', 'The provider connection code',
        'Look for the hard-coded CLI paragraph', 'Shared CLI instructions have left the Rust client', 'INLINE_CLI')
    add('navigation', 'compact', 'policy compact', 'A new chat',
        'Inspect the provider-facing instructions',
        'One navigation entry points to group help. Detailed CLI recipes stay out of startup.',
        'INLINE_EXAMPLES', capture=True)

    item('references', 'Give each agent command a reachable guide. Keep examples and flags in area skills and their references.')
    add('references', 'all-routes', 'library all-routes', 'All built-in features enabled',
        'Follow every agent command to its registered guide', 'Every current command and future addition has a reachable reference', 'GUIDE_GAPS')
    for k, (description, _) in AREAS.items():
        item(k, description + ' Verify each command against its assigned guide and help.')
    for path in sorted(lib.commands):
        area = next(k for k, (_, names) in AREAS.items() if path.split()[0] in names.split())
        missing = not lib.teaches(path)
        arg = ('reference ' if missing else 'existing ') + shlex.quote(path)
        add(area, 'guide-' + path.replace(' ', '-'), arg, 'Built-in guides with optional features enabled',
            f'Look up atelier {path} through its assigned guide and --help',
            f'The agent can read the exact atelier {path} invocation and its help'
            + (' on demand' if missing else ''), 'UNTAUGHT atelier ' + path if missing else None)
    for k, text in requirements.items():
        item(k, text)
    for key, then in [('lazy', 'Only automatic skill descriptions load before a skill is selected'),
                      ('preserve', 'Task, team, ledger, browser isolation and proof instructions remain available'),
                      ('roles', 'Orchestrator review and worker reporting rules survive the shorter prompt')]:
        add('edge-cases', key, 'policy ' + key, 'Clean isolated chats',
            'Inspect the actual guidance sent to the provider', then, capture=True)
    add('edge-cases', 'sift-off', 'library sift-off', 'Optional Sift features disabled',
        'List available skills', 'No Sift entry is advertised')
    add('edge-cases', 'private', 'library private', 'A new chat',
        'Inspect its command registry', 'Only the user can approve tasks')
    for key, (path, terms) in RECIPES.items():
        add('docs-updated', 'recipe-' + key, 'library ' + key, 'A pinned library in a clean project',
            f'Read the area skill and linked Markdown for atelier {path}',
            'The guide covers ' + ', '.join(terms), 'MISSING_RECIPE ' + key)
    add('docs-updated', 'guide-doc', 'library guide-doc', 'The repository CLI guide',
        'Look up command discovery', 'Show group discovery, search and command help', 'NO_GROUP_EXAMPLE')
    add('docs-updated', 'stale-settings', 'library stale-settings', 'A chat with an authorized settings change',
        'Read atelier-settings', 'Explain scoped edits without directing routine changes back to the user', 'STALE_HANDOFF')

    return dict(type='feature', title='Shorten Atelier prompts and load CLI instructions by area',
        why='315 commands lack guidance in their assigned skills. The connection code repeats CLI instructions. Agents need a compact index and detailed help only when needed.',
        plan=dict(outcome=f'Every agent receives a shorter prompt than before #143. The main Markdown points to groups, search and help. Area skills teach all {len(lib.commands)} agent commands on demand, including account fallback and reviews.',
                  criteria=[v for k, v in items.items() if k not in requirements],
                  requirements=[items[k] for k in requirements]))


def check_all(lib):
    """Run the checks together, requiring on-demand coverage for every command."""
    spec = plan(lib)['plan']
    count = 0
    for item in spec['criteria'] + spec['requirements']:
        for check in item['checks']:
            op, key = shlex.split(check['command'].removeprefix(RUN + ' '))
            if op == 'policy':
                check_policy(key)
            elif op in ('reference', 'existing'):
                reference(lib, key, added=True)
            elif op == 'library' and key == 'sift-off':
                with tempfile.TemporaryDirectory(dir=HERE.parent, prefix='.e2e-run-guidance-') as root:
                    check_lib(Library(root, sift=False), key)
            elif op == 'library':
                check_lib(lib, key)
            else:
                raise ValueError(op)
            count += 1
    print(f'{count} checks passed across {len(lib.commands)} agent commands')


if __name__ == '__main__':
    op, *args = sys.argv[1:]
    if op == 'policy':
        check_policy(*args)
    else:
        with tempfile.TemporaryDirectory(dir=HERE.parent, prefix='.e2e-run-guidance-') as folder:
            library = Library(folder, sift=args != ['sift-off'])
            if op == '--all':
                check_all(library)
            elif op == '--plan':
                print(json.dumps(plan(library)))
            elif op in ('reference', 'existing'):
                reference(library, args[0], added=op == 'reference')
            elif op == 'library':
                check_lib(library, *args)
            else:
                raise ValueError(op)
    if op != '--plan':
        print('PASS', *sys.argv[1:])
