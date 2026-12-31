"""Effective settings, context, presets and operations against disposable state."""
import json
from pathlib import Path
import random
import subprocess

from check import DEFAULT, eq, execute as cli, field, item, live, populated, row
from agents import BRIEF, start, wait_for, show

item('settings', 'Discover every setting and its type, allowed values, default, source, scope and activation time. Read and change individual values without replacing unrelated fields.')
item('scopes', 'Support installation, project, account, chat, worker and device overrides, validation, conflict detection, reset and undo.')
item('presets', 'Save reusable role presets with account priorities, provider, model, effort, tools, skills, permissions, budgets, fallback order and completion behaviour.')
item('context', 'Give every agent a concise startup summary, detailed current context, available capabilities, installation health and guidance for finding further actions.')
item('workspace', 'Operate the project, worktree, files, Git, terminal and search features from the CLI. Verify effects in the project and via fresh reads.')
item('messages', 'Manage messages, queued prompts, attachments, tools, processes, questions, workers and subagents. Show actual text, state, IDs and outcomes.')
item('devices', 'Target a device and window, synchronize local preferences, queue offline changes, distinguish a request from an acknowledgement and protect private drafts.')


def scope(s, where):
    return {'global': ['--scope', 'global'], 'project': ['--project', s.project_id],
            'account': ['--provider', s.provider, '--account', s.account],
            'chat': ['--chat', s.chat], 'device': ['--device', 'desktop']}[where]


def setting(s, key, where, sample):
    if where == 'device':
        connect(s)
    target = scope(s, where)
    meta = cli(s, ['settings', 'describe', key, *target])
    eq(meta['key'], key)
    assert where in meta['scopes']
    for prop in ('description', 'type', 'source', 'applies'):
        populated(meta[prop])
    for prop in ('value', 'default', 'allowed'):
        assert prop in meta
    if sample == 'preview':
        # The PC running this check has no paired device, passkey or service manager.
        # Validate the target and available operations without changing the host.
        populated(meta['actions'])
        for action in meta['actions']:
            assert action['command'].startswith('atelier ')
            assert not action['command'].startswith('atelier app show')
        assert any(a['id'] in ('read', 'get', 'list', 'show', 'status') for a in meta['actions'])
        if not meta.get('readOnlyReason'):
            assert any(a['id'] in ('write', 'set', 'configure', 'update', 'manage', 'run') for a in meta['actions'])
        eq(cli(s, ['settings', 'get', key, *target])['value'], meta['value'])
        return
    values = {'$model': s.model, '$provider': s.provider, '$account': s.account, '$root': str(s.project)}
    value = values.get(sample, sample) if isinstance(sample, str) else sample
    args = ['settings', 'set', key, json.dumps(value), *target]
    cli(s, args)
    eq(cli(s, ['settings', 'get', key, *target])['value'], value)


SETTINGS = {
    'global': {
        'terminal.shell': '/bin/bash', 'projects.tags': ['Fruit'], 'notifications.types': 'preview',
        'notifications.test': 'preview', 'notifications.push': 'preview', 'android.install': 'preview',
        'android.version': 'preview', 'android.connection': 'preview',
        'accounts.default': '$account', 'new-chat.provider': '$provider', 'new-chat.model': '$model',
        'new-chat.account': '$account', 'new-chat.effort': 'high', 'new-chat.permissionMode': 'default',
        'new-chat.autoApprove': False, 'workers.enabled': True, 'workers.account': '$account',
        'workers.provider': '$provider', 'workers.model': '$model', 'workers.effort': 'low',
        'review.account': '$account', 'review.provider': '$provider', 'review.reviewer': 'reviewer',
        'search.account': '$account', 'search.model': '$model', 'search.timeout': 45,
        'commit-message.account': '$account', 'commit-message.model': '$model',
        'tasks.enabled': True, 'tasks.requireApproval': True, 'tasks.requireMerge': True,
        'tasks.types': 'preview', 'watchers.presets': 'preview',
        'sift.enabled': False, 'sift.accounts': 'preview', 'sift.searchInterval': 120,
        'sift.languages': ['en'], 'sift.backgroundTranslation': False, 'sift.skipSegments': ['intro'],
        'sift.notificationThreshold': 75, 'sift.notificationLimit': 4, 'sift.pauseScoring': True,
        'sift.dailyLimit': 25, 'sift.weeklyLimit': 60, 'sift.criteria': 'preview',
        'sift.scoring.account': '$account', 'sift.sorting.account': '$account', 'sift.translation.account': '$account',
        'limits.autoResume': True, 'limits.selection': 'preferred', 'limits.allowPaid': False,
        'storage.cleanup': 'preview', 'storage.archive': 'preview', 'storage.usage': 'preview',
        'memory.limit': 'preview', 'remote.enabled': 'preview', 'remote.address': 'preview',
        'remote.port': 'preview', 'root.grants': 'preview', 'root.passkeys': 'preview',
        'update.automatic': False, 'update.providers': 'preview', 'dependencies.paths': 'preview',
    },
    'project': {
        'project.name': 'Fruit trees', 'project.summary': 'Orchard inventory', 'project.folder': '$root',
        'project.tags': ['Fruit'], 'project.chatNames': 'Orchard {title}',
        'tasks.targetBranch': 'main', 'tasks.enabled': True, 'tasks.requireApproval': True,
        'tasks.requireMerge': True, 'workflows.definitions': 'preview', 'watchers.presets': 'preview',
        'ledger.topics': 'preview', 'library.instructions': 'preview', 'library.skills': 'preview',
        'library.commands': 'preview', 'library.outputStyles': 'preview', 'library.memory': 'preview',
        'library.files': 'preview', 'provider.defaults': 'preview', 'provider.options': 'preview',
        'connectors.servers': 'preview', 'plugins.installed': 'preview',
    },
    'account': {
        'provider.defaults': 'preview', 'provider.options': 'preview', 'provider.model': '$model',
        'provider.permissions': 'preview', 'provider.files': 'preview', 'connectors.servers': 'preview',
        'plugins.installed': 'preview', 'limits.stopAt': 80,
    },
    'chat': {'chat.model': 'fixture-model-two', 'chat.effort': 'high', 'chat.autoApprove': False},
    'device': {
        'appearance.theme': 'preview', 'appearance.fontSize': 'preview', 'notifications.types': 'preview',
        'notifications.push': 'preview', 'chat.filters': 'preview', 'chat.layout': 'preview',
        'editor.openFiles': 'preview', 'chat.drafts': 'preview', 'sift.player': 'preview',
    },
}
for where, options in SETTINGS.items():
    for key, value in options.items():
        name = 'setting-' + where + '-' + key.lower().replace('.', '-')
        action = 'Describe' if value == 'preview' else 'Inspect and update'
        then = ('The schema lists effective and default values, allowed values, origin, activation time and commands'
                if value == 'preview' else 'A separate CLI read returns the requested value at that scope and the schema describes it')
        live('settings', name, 'settings describe', f'{action} {key} at {where} scope', then,
             lambda s, k=key, w=where, v=value: setting(s, k, w, v))


def override(s, feature):
    key = 'project.summary'
    target = f' --project {s.project_id}'
    read = lambda: cli(s, 'settings get ' + key + target)
    if feature == 'round-trip':
        rng = random.Random(22)
        for _ in range(20):
            text = ''.join(rng.choices('ab /"é水果$%\\#?', k=18)).strip()
            cli(s, ['settings', 'set', key, json.dumps(text), '--project', s.project_id])
            eq(read()['value'], text)
    elif feature == 'reset':
        cli(s, 'settings set tasks.enabled true --scope global')
        cli(s, 'settings set tasks.enabled false' + target)
        cli(s, 'settings reset tasks.enabled' + target)
        actual = cli(s, 'settings get tasks.enabled' + target)
        eq(actual['source'], 'global')
        eq(actual['value'], True)
    elif feature == 'search':
        hits = cli(s, 'settings search "automatic approval"')
        assert 'new-chat.autoApprove' in [r['key'] for r in hits]
    elif feature == 'stale':
        old = read()['revision']
        cli(s, 'settings set project.summary first' + target)
        cli(s, f'settings set project.summary stale --revision {old}' + target, fail='conflict')
        eq(read()['value'], 'first')
    elif feature == 'sibling':
        cli(s, 'settings set project.summary Apples' + target)
        cli(s, 'settings set project.name Pears' + target)
        eq(read()['value'], 'Apples')
    elif feature == 'worker':
        cid = start(s, True)
        cli(s, f'settings set chat.effort high --worker {cid}')
        eq(cli(s, f'settings get chat.effort --worker {cid}')['value'], 'high')
    elif feature == 'unknown':
        cli(s, 'settings describe no.such.field', fail='unknown_setting')
    elif feature == 'validation':
        before = cli(s, 'settings get limits.stopAt --account orchard')
        cli(s, 'settings set limits.stopAt 101 --account orchard', fail='invalid_value')
        eq(cli(s, 'settings get limits.stopAt --account orchard')['value'], before['value'])
    elif feature == 'wrong-scope':
        cli(s, 'settings set project.name Orchard --scope global', fail='invalid_scope')
    elif feature == 'history':
        cli(s, 'settings set project.summary changed' + target)
        entry = cli(s, 'settings history project.summary' + target)[0]
        eq(entry['after'], 'changed')
        eq(entry['actor'], s.chat)
    elif feature == 'undo':
        old = read()['value']
        edit = cli(s, 'settings set project.summary changed' + target)
        cli(s, 'settings undo ' + edit['changeId'])
        eq(read()['value'], old)
    elif feature == 'atomic':
        old = read()['value']
        cli(s, 'settings patch' + target, {key: 'changed', 'tasks.enabled': 'invalid'}, fail='invalid_value')
        eq(read()['value'], old)


for feature, effect in {
    'round-trip': 'Random Unicode, quotation marks and shell metacharacters round-trip unchanged',
    'reset': 'Removing a project override restores the inherited global value and source',
    'search': 'Search resolves automatic approval to the exact key',
    'stale': 'Reject a stale write and retain the newer value',
    'sibling': 'Updating a name preserves a simultaneous summary change',
    'worker': 'A worker override can be read by worker ID', 'unknown': 'Identify an unknown setting',
    'validation': 'Reject a threshold above 100 without changing its previous value',
    'wrong-scope': 'Reject an invalid scope', 'history': 'Report who changed a field and its new value',
    'undo': 'Restore the prior field value', 'atomic': 'A bad field rolls back the whole batch',
}.items():
    verb = {'history': 'history', 'undo': 'undo', 'atomic': 'patch', 'search': 'search', 'reset': 'reset'}.get(feature, 'describe')
    live('scopes', 'scope-' + feature, 'settings ' + verb, 'Exercise settings ' + feature, effect,
         lambda s, f=feature: override(s, f))


def context(s, key):
    answer = cli(s, 'context')
    expected = {'chat.id': s.chat, 'project.id': s.project_id, 'project.path': str(s.project),
                'worktree.path': str(s.project), 'provider': s.provider, 'model': s.model, 'account': 'system'}
    if key in expected:
        eq(field(answer, key), expected[key])
    elif key == 'accounts':
        assert s.account in json.dumps(answer[key]) and s.signed_out in json.dumps(answer[key])
    elif key == 'providers':
        assert s.provider in json.dumps(answer[key]) and s.other in json.dumps(answer[key])
    elif key == 'parent':
        cid = start(s, True)
        s.env['ATELIER_CHAT_SESSION_ID'] = cid
        eq(cli(s, 'context')['parent'], s.chat)
    elif key == 'workers':
        cid = start(s, True)
        assert cid in json.dumps(cli(s, 'context')['workers'])
    elif key == 'startup':
        prompt = cli(s, 'context --startup')['guidance']
        assert all(x in prompt for x in ('atelier context', 'atelier app find', 'atelier account', 'atelier chat'))
        assert len(prompt) < 6000
    else:
        value = field(answer, key)
        assert isinstance(value, (dict, list, str, float, int)) and value != ''


for prop in ('chat.id project.id project.path worktree.path provider model account permissions settings accounts providers '
             'tools skills plugins connectors pending blocked contextRemaining usageRemaining parent workers delegation '
             'activeAgents tasks workflows topics capabilities startup').split():
    live('context', 'context-' + prop.lower().replace('.', '-'), 'context',
         'Read the agent’s current environment', 'The result reports ' + prop + ' for the calling session',
         lambda s, k=prop: context(s, k))


def preset(s, prop):
    config = dict(id='fruit', provider=s.provider, accounts=[s.account, 'system'], model=s.model, effort='high',
                  tools=['Read'], skills=['atelier-chats'], permissionMode='default', budget=3,
                  selection='preferred', completion='close-on-accept')
    cli(s, 'preset save', config)
    if prop == 'apply':
        cli(s, 'worker enable')
        cid = cli(s, ['worker', 'start', '--preset', 'fruit', '--title', 'Fruit', '--text', BRIEF])['id']
        actual = show(s, cid)
        eq([actual[k] for k in ('provider', 'account', 'model', 'effort')], [s.provider, s.account, s.model, 'high'])
    elif prop == 'delete':
        cli(s, 'preset delete fruit')
        cli(s, 'preset show fruit', fail='not_found')
    elif prop == 'roles':
        known = {r['id'] for r in cli(s, 'preset list')}
        assert {'implementation', 'external-review', 'research', 'qa', 'frontend-design', 'maintenance', 'fast'} <= known
    else:
        eq(cli(s, 'preset show fruit')[prop], config[prop])


for prop in 'provider accounts model effort tools skills permissionMode budget selection completion apply delete roles'.split():
    live('presets', 'preset-' + prop.lower(), 'preset save', 'Save and use a named agent preset',
         {'apply': 'The new worker uses the preset’s effective options', 'roles': 'All seven proposed roles are discoverable',
          'delete': 'A deleted preset no longer resolves'}.get(prop, 'Preserve the preset’s ' + prop),
         lambda s, key=prop: preset(s, key))


def workspace(s, key):
    file = s.project / 'sample.txt'
    git = lambda *args: subprocess.check_output(['git', *args], cwd=s.project, env=s.env, text=True).strip()
    if key == 'file read':
        eq(cli(s, key + ' sample.txt')['text'], file.read_text())
    elif key == 'file write':
        cli(s, key + ' sample.txt', {'text': '梨\n'})
        eq(file.read_text(), '梨\n')
    elif key in ('file rename', 'file duplicate', 'file move'):
        dest = s.project / 'new name.txt'
        cli(s, [*key.split(), 'sample.txt', dest.name])
        eq(dest.read_text(), 'orchard\n')
        eq(file.exists(), key == 'file duplicate')
    elif key == 'file delete':
        cli(s, key + ' sample.txt')
        assert not file.exists() and s.project.is_dir()
    elif key == 'file list':
        assert 'sample.txt' in [f['name'] for f in cli(s, key)]
    elif key == 'file escape':
        private = s.root / 'outside.txt'
        private.write_text('private')
        (s.project / 'alias').symlink_to(private)
        cli(s, 'file write alias', {'text': 'replacement'}, fail='outside_project')
        eq(private.read_text(), 'private')
    elif key == 'search files':
        hit = row(cli(s, key + ' orchard'), path='sample.txt')
        eq(hit['line'], 1)
    elif key == 'search chats':
        cid = start(s, brief=BRIEF)
        wait_for(s, cid, 'idle')
        assert cid in json.dumps(cli(s, key + ' "orchard brief"'))
    elif key == 'git branches':
        eq(row(cli(s, key), name='main')['current'], True)
    elif key == 'git log':
        eq(cli(s, key)[0]['sha'], git('rev-parse', 'HEAD'))
    elif key == 'git show':
        assert 'seed' in json.dumps(cli(s, key + ' HEAD^'))
    elif key.startswith('git '):
        file.write_text('pears\n')
        if key == 'git status':
            assert 'sample.txt' in json.dumps(cli(s, key)['modified'])
        elif key == 'git diff':
            assert '+pears' in json.dumps(cli(s, key))
        elif key == 'git discard':
            cli(s, key + ' sample.txt')
            eq(file.read_text(), 'orchard\n')
        elif key == 'git stash':
            cli(s, key + ' push')
            eq(file.read_text(), 'orchard\n')
            cli(s, key + ' pop')
            eq(file.read_text(), 'pears\n')
        elif key == 'git stage':
            cli(s, key + ' sample.txt')
            eq(git('diff', '--cached', '--name-only'), file.name)
        elif key == 'git unstage':
            git('add', file.name)
            cli(s, key + ' sample.txt')
            eq(git('diff', '--cached', '--name-only'), '')
            eq(file.read_text(), 'pears\n')
    elif key == 'project set':
        cli(s, [*key.split(), s.project_id], {'manifest': {'project': {'summary': 'Apples'}}})
        eq(cli(s, f'project show {s.project_id}')['summary'], 'Apples')
    elif key in ('project archive', 'project restore'):
        cli(s, 'project archive ' + s.project_id)
        if key == 'project restore':
            cli(s, key + ' ' + s.project_id)
        eq(cli(s, f'project show {s.project_id}')['archived'], key == 'project archive')
    elif key == 'project register':
        root = s.root / 'new'
        root.mkdir()
        pid = cli(s, ['project', 'register', str(root)])['id']
        eq(cli(s, 'project show ' + pid)['path'], str(root))
    elif key == 'worktree create':
        result = cli(s, key + ' --branch harvest')
        assert Path(result['path']).is_relative_to(s.project / 'worktrees')
        assert 'refs/heads/harvest' in git('worktree', 'list', '--porcelain')
    elif key == 'worktree measure':
        assert cli(s, [*key.split(), str(s.project)])['bytes'] >= file.stat().st_size
    elif key == 'dashboard show':
        assert s.project_id in json.dumps(cli(s, key)['projects'])
    elif key.startswith('terminal '):
        tid = cli(s, 'terminal open --shell /bin/bash')['id']
        if key == 'terminal list':
            eq(row(cli(s, key), id=tid)['cwd'], str(s.project))
        elif key == 'terminal close':
            cli(s, key + ' ' + tid)
            assert tid not in [r['id'] for r in cli(s, 'terminal list')]
        elif key == 'terminal read':
            cli(s, ['terminal', 'send', tid, '--text', 'cat sample.txt\n'])
            assert 'orchard' in cli(s, key + ' ' + tid + ' --wait 1')['text']
    else:
        raise ValueError(key)


for key, label in {
    'file list': 'List sample.txt in the project root', 'file read': 'Read the exact content including its newline',
    'file write': 'Write Unicode content to disk', 'file rename': 'Rename a file to a name containing spaces',
    'file move': 'Move content and remove the old path', 'file duplicate': 'Duplicate content and preserve the source',
    'file delete': 'Delete only the selected file', 'file escape': 'Reject an out-of-scope symlink write',
    'search files': 'Locate the exact matching file and line', 'search chats': 'Find the newly created conversation by its message',
    'git status': 'List an unstaged path', 'git diff': 'Show the new line of a real diff', 'git branches': 'Identify the current branch',
    'git log': 'Return the current commit SHA first', 'git show': 'Show a previous revision', 'git discard': 'Restore tracked content',
    'git stash': 'Stash and restore the local edit', 'git stage': 'Add the file to the index',
    'git unstage': 'Remove from the index while retaining the edit', 'project register': 'Register a new directory',
    'project set': 'Persist a new summary', 'project archive': 'Archive a project', 'project restore': 'Restore the archived project',
    'worktree create': 'Create the requested branch in the project worktrees directory', 'worktree measure': 'Report checkout size',
    'dashboard show': 'Include the registered project', 'terminal list': 'List an opened shell and working directory',
    'terminal read': 'Read the actual shell output after sending input', 'terminal close': 'Remove the closed shell from live terminals',
}.items():
    live('workspace', key.replace(' ', '-'), 'file write' if key == 'file escape' else key,
         'Exercise ' + key + ' in the fixture repository', label, lambda s, k=key: workspace(s, k))


def message(s, op):
    if op == 'attachment':
        ref = cli(s, 'attachment upload sample.txt')['id']
        saved = s.project / 'saved.txt'
        cli(s, ['attachment', 'download', ref, '--output', str(saved)])
        eq(saved.read_bytes(), (s.project / 'sample.txt').read_bytes())
        return
    if op == 'reload':
        cid = start(s)
        before = show(s, cid)
        cli(s, 'chat reload ' + cid)
        assert show(s, cid)['revision'] != before['revision']
        return
    if op == 'questions':
        cid = start(s, brief='ask which database and which checks')
        result = cli(s, f'chat questions {cid} --wait 1')
        assert 'database' in json.dumps(result).lower()
        return
    cid = start(s, brief='run the long command')
    wait_for(s, cid, 'running_tool')
    if op == 'processes':
        assert show(s, cid)['pid'] in [p['pid'] for p in cli(s, 'chat processes ' + cid)]
    elif op == 'tools':
        populated(cli(s, 'chat tools ' + cid)[0]['id'])
    elif op == 'interrupt':
        cli(s, ['chat', 'send', cid, '--urgent', '--text', BRIEF])
        wait_for(s, cid, 'idle')
        assert BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
    else:
        ids = [cli(s, ['chat', 'send', cid, '--queue', '--text', note])['id'] for note in ['Alpha', 'Beta']]
        if op == 'cancel':
            cli(s, f'chat cancel {cid} {ids[0]}')
            ids.pop(0)
        elif op == 'reorder':
            cli(s, f'chat reorder {cid} {ids[1]} --before {ids[0]}')
            ids.reverse()
        eq([r['id'] for r in cli(s, f'chat queue {cid}')], ids)


for key, effect in {
    'attachment': 'Upload and download the same bytes by ID', 'reload': 'Reload the targeted chat, changing its revision',
    'questions': 'Read the pending database question', 'processes': 'Identify the active process by PID',
    'tools': 'Read the running tool call ID', 'interrupt': 'Deliver the urgent message after interrupting the active tool',
    'queue': 'Keep two queued prompts in order', 'cancel': 'Cancel just the selected message', 'reorder': 'Move the second prompt before the first',
}.items():
    command = {'reload': 'chat show', 'attachment': 'attachment upload', 'interrupt': 'chat messages'}.get(key, 'chat ' + key)
    live('messages', 'message-' + key, command, 'Exercise ' + key + ' on an active chat', effect, lambda s, op=key: message(s, op))


def device(s, key):
    # No browser is connected. The server must never claim a local action reached a device.
    if key == 'list':
        eq(cli(s, 'device list'), [])
    elif key == 'unknown':
        cli(s, 'device show unpaired', fail='unknown_device')
    elif key == 'drafts':
        cli(s, 'device drafts unpaired', fail='permission_denied')
    else:
        request = cli(s, ['device', 'open', 'unpaired', '--' + key, s.chat], fail='unknown_device')
        assert request.get('applied') is not True


for key in ('list', 'unknown', 'drafts', 'chat', 'file', 'settings', 'message'):
    verb = key if key in ('list', 'drafts') else 'show' if key == 'unknown' else 'open'
    live('devices', 'unpaired-' + key, 'device ' + verb, 'Request device ' + key + ' with no paired device',
         'Do not expose private data or report a successful device action' if key != 'list' else 'No connected devices appear',
         lambda s, k=key: device(s, k))


def connect(s, device='desktop', window='main', online=True):
    # The test client plays the browser side of synchronization on this
    # disposable server only. The server answers the real CLI in a new process.
    return s.api('/api/devices/sync', {
        'device': device, 'window': window, 'online': online, 'revision': 1,
        'screen': {'chatId': s.chat, 'tab': 'files', 'openFiles': ['sample.txt'],
                   'controls': [{'id': 'save', 'enabled': False, 'reason': 'No changes'}]},
        'notifications': {'enabled': True}, 'preferences': {'appearance.theme': 'dark'},
        'drafts': [{'chat': s.chat, 'text': 'unshared draft text'}],
    })


def sync(s, key):
    connect(s)
    connect(s, 'tablet', 'second')
    if key == 'window':
        eq(row(cli(s, 'device windows desktop'), id='main')['device'], 'desktop')
    elif key == 'screen':
        screen = cli(s, 'device screen desktop --window main')
        eq([screen['chatId'], screen['tab'], screen['openFiles']], [s.chat, 'files', ['sample.txt']])
        assert 'unshared draft text' not in json.dumps(screen)
    elif key == 'controls':
        disabled = row(cli(s, 'device controls desktop'), id='save')
        eq(disabled['enabled'], False)
        eq(disabled['reason'], 'No changes')
    elif key == 'notifications':
        eq(cli(s, 'device notifications desktop')['enabled'], True)
    elif key == 'preferences':
        eq(cli(s, 'settings get appearance.theme --device desktop')['value'], 'dark')
    elif key == 'drafts':
        cli(s, 'permissions set --chat self --deny device.drafts')
        cli(s, 'device drafts desktop', fail='permission_denied')
        assert 'unshared draft text' not in json.dumps(cli(s, 'device show desktop'))
    else:
        connect(s, online=False)
        flag, value = {'chat': ('--chat', s.chat), 'settings': ('--settings', 'appearance.theme'),
                       'file': ('--file', 'sample.txt'), 'message': ('--message', 'message-1')}.get(key, ('--chat', s.chat))
        request = cli(s, ['device', 'open', 'desktop', '--window', 'main', flag, value])
        eq(request['state'], 'queued')
        rid = request['id']
        assert not any(p['id'] == rid for p in connect(s, 'tablet', 'second')['pending'])
        commands = connect(s)['pending']
        cmd = row(commands, id=rid)
        eq(cmd['window'], 'main')
        eq(cmd['target'], value)
        if key == 'ack':
            s.api('/api/devices/ack', {'device': 'desktop', 'window': 'main', 'id': rid, 'status': 'applied'})
            eq(row(cli(s, 'device acknowledgements desktop'), id=rid)['status'], 'applied')
            assert not any(p['id'] == rid for p in connect(s)['pending'])
        elif key == 'stale':
            eq(row(cli(s, 'device pending desktop'), id=rid)['state'], 'pending')
        elif key == 'rejected':
            s.api('/api/devices/ack', {'device': 'desktop', 'window': 'main', 'id': rid,
                                       'status': 'failed', 'reason': 'No access'})
            eq(row(cli(s, 'device acknowledgements desktop'), id=rid)['reason'], 'No access')


for key, label in {
    'window': 'Resolve the window on the specified device', 'screen': 'Expose the active chat, tab and files without leaking draft text',
    'controls': 'Report the actual reason Save is disabled', 'notifications': 'Show device-specific notification state',
    'preferences': 'Read the synchronized device theme', 'drafts': 'Deny private draft access without a grant',
    'chat': 'Deliver the queued chat navigation to the correct window after reconnect',
    'settings': 'Deliver a settings target after reconnect', 'file': 'Deliver an editor target after reconnect',
    'message': 'Deliver a message target after reconnect', 'ack': 'Mark applied only after acknowledgement and never replay it',
    'stale': 'Keep an unacknowledged action pending', 'rejected': 'Surface a rejection from the device',
}.items():
    command = {'window': 'windows', 'screen': 'screen', 'controls': 'controls', 'notifications': 'notifications',
               'preferences': 'preferences', 'drafts': 'drafts'}.get(key, 'open')
    live('devices', 'device-sync-' + key, 'device ' + command, 'Synchronize the requested device for ' + key,
         label, lambda s, k=key: sync(s, k), 'A desktop and a tablet connected to a disposable Atelier server')
