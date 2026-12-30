"""Test the public CLI catalogue, search and UI mappings, including existing commands."""
import json
from pathlib import Path
import re

from check import ROOT, case, item, need, offline, populated, eq, live, execute as cli
from agents import start

# Each line identifies a distinct operation in a UI area. The action must
# resolve to a callable agent command. Merely finding its section is insufficient.
AREAS = {
    'navigation': ('Expose the dashboard, activity, inbox, project organization, navigation, history and worktrees.', '''
dashboard projects|recent|activity|counts
inbox list|waiting|errors|decisions
notification list|read|test|subscribe|unsubscribe
project list|show|probe|init|register|edit|archive|restore|remove|tags|storage|migrate|name-preview
worktree list|create|show|measure|delete|restore
search chats|files|messages|ask
'''),
    'conversation': ('Expose chat history, pending requests, native subagents, message delivery, process controls, results and artifacts.', '''
chat list|read|show|settings|create|set|switch|rename|move|fork|stop|close|resume|reload|archive|restore|delete
chat messages|send|queue|cancel|reorder|export|import|history|tools|processes|questions|answer|stop-main|compact|restore-folder
subagent list|show|send|park|stop
process list|show|stop
tool-call show|result
attachment list|upload|show|download|reuse
artifact list|show|download
presentation widgets|images|comparisons|videos|artifacts
mention resolve
'''),
    'worker-actions': ('Expose worker reports, human and delegated questions, restarts, failure handling, resources, transfers and lifecycle controls.', '''
worker enable|disable|defaults|defaults set|start|show|set|switch|list|read|send|queue|cancel|stop|close|resume|restart
worker accept|answer|transfer|tree|progress|usage|reports|wait
'''),
    'integrations': ('Extend the central connector and plugin work with direct management, account and project targeting, authentication, diagnostics and tool discovery.', '''
connector list|show|add|remove|enable|disable|login|logout|cancel|reconnect|tools|configure
mcp list|add|remove|enable|disable|login|logout|detail|catalogue
plugin list|find|show|install|uninstall|enable|disable|configure
marketplace list|add|remove
provider defaults|settings|configure|models|capabilities|update
account list|show|refresh|available|recommend|create|rename|default|delete|login|logout|copy
'''),
    'guidance': ('Expose effective guidance, instructions, agent files, memory, watcher presets and ledger management across supported scopes.', '''
library list|show|save|delete|effective
agent-file list|read|write|delete
tool memory list|show|add|edit|remove
tool ledger topic create|topic list|topic rename|topic merge|topic delete|attach|detach|context|list|search|contest|explain|finish|add
tool watcher list|show|set|add|pause|resume|run|runs|remove|notes|dismiss|presets|preset show|preset save|preset delete
'''),
    'planning': ('Cover task proposals, checks, review and merge requests, coverage evidence, creating tasks from cells, workflow stages, triggers, retries and continuation. Keep personal decisions attributed to the user.', '''
task list|show|propose|proposals|create|start|check|results|evidence|amend|review|merge|release|block|unblock|note|take|done|cancel
task types|types create|types edit|types disable|types enable|types undo
grid list|show|next|draft|checks|change|order|cases|review|discover|prove|verify|na|pass|note|reopen|audit|evidence|create-task
workflow list|show|save|delete|start|runs|stages|items|history|pause|continue|retry|stop|wait|block|done|triggers
'''),
    'development': ('Expose files, editor, Git including conflicts and synchronization, terminals, browser and screen checks.', '''
file list|read|write|rename|duplicate|move|delete|preview|media
editor state|open|close|diff
git status|branches|branch|switch|diff|stage|unstage|discard|commit|message|log|show|remotes|stash|conflicts|resolve|sync
terminal list|open|attach|send|read|history|close
tool chrome status|up|env|down
tool screen-check capture|check|compare|windows
'''),
    'resources': ('Expose spending, context, usage history and limits, storage, recovery, upgrades, dependencies, service health, remote access and root grants.', '''
usage show|windows|history|reset|cost|tokens|context|breakdown
storage usage|largest|rules|preview|cleanup|archives|restore|delete|unused|compact
memory usage|processes|terminate
system health|logs|version|dependencies|paths|diagnose
service status|install|uninstall
update check|install|skip|providers
remote status|configure|diagnose
sudo request|status|list|wait|extend|log|revoke|undo
'''),
    'sift-actions': ('Expose all Sift screens, accounts, creators, criteria, search, video details, playback state, scoring, translation, imports, queues and errors.', '''
sift videos|show|transcript|rate|save|score|topic list|topic add|topic edit|topic delete|settings show|settings set
sift enable|disable|delete|status|retry|search|accounts|creators|criteria|notifications|import|progress|queue
sift playback|segments|translate|chat
'''),
    'device-actions': ('Expose target devices, windows, page and selection state, UI controls, drafts, acknowledgements, synchronization and notification status.', '''
device list|show|windows|open|preferences|sync|pending|acknowledgements|notifications|drafts|controls|screen
'''),
}


def actions(controls, command):
    prefix = 'atelier ' + command
    for control in controls:
        for action in control['actions']:
            words = action.get('command', '')
            if words == prefix or words.startswith(prefix + ' '):
                yield control, action


def binding(command):
    controls = json.loads(offline('app', 'controls', '--json'))
    links = [(c, a) for c, a in actions(controls, command)
             if a['actor'] == 'agent' and a.get('outputs') and a.get('verify')]
    need(links, f'No executable UI action with result and verification for atelier {command}')
    catalog = {r['path']: r for r in json.loads(offline('commands', '--json'))}
    entry = catalog[command]
    eq(entry['audience'], 'agent')
    for c, a in links:
        populated(c['summary'])
        populated(c['link'])
        assert isinstance(c['params'], list)
        assert 'permissions' in a and 'availability' in a
        assert a['verify'].startswith('atelier ')
        assert a['verify'] != 'atelier app show'
        assert not a['command'].startswith('atelier app show ')
    # Check the actual documented parser, not just a string in a controls file.
    help_text = offline(*command.split(), '--help')
    assert entry['summary'] in help_text and 'atelier ' + command in help_text


for key, (text, listing) in AREAS.items():
    item(key, text)
    for line in listing.strip().splitlines():
        # First operation is one word after the namespace, except "topic create".
        part, *rest = line.split('|')
        prefix, first = part.rsplit(' ', 1)
        if prefix.endswith(' topic'):
            prefix, first = prefix[:-6], 'topic ' + first
        for op in [first, *rest]:
            path = prefix + ' ' + op
            case(key, 'ui-' + path.replace(' ', '-'), 'The UI exposes ' + path,
                 'Inspect app controls and resolve the agent command and its help',
                 'The UI action maps to atelier ' + path + ' with permissions, availability, result schema and a verification command',
                 lambda p=path: binding(p))


item('discovery', 'Search by intent. Return the actual command with parameters, choices, current state, permission requirements, examples, verification and recovery steps.')


def find(text, command):
    results = json.loads(offline('app', 'find', text, '--json'))
    hits = list(actions(results[:3], command))
    need(any(a['actor'] == 'agent' and a.get('verify') for _, a in hits),
         f'No actionable result for {text!r} using {command}')
    c, a = next((c, a) for c, a in hits if a['actor'] == 'agent' and a.get('verify'))
    for prop in ('summary', 'title', 'link'):
        populated(c[prop])
    for prop in ('inputs', 'outputs', 'permissions', 'availability', 'example', 'verify', 'recovery'):
        assert prop in a and a[prop] is not None, (prop, a)
    assert a['example'].startswith('atelier ' + command)


for question, command in {
    'change this worker’s account': 'worker switch',
    'which account can review my changes': 'account recommend',
    'why is this chat stopped': 'doctor',
    'disable automatic task approval': 'settings set',
    'start a chat in another worktree': 'chat create',
    'which accounts still have usage left': 'account available',
    'list my signed in accounts': 'account list',
    'which reviewer is available': 'review available',
    'what is using my memory': 'memory processes',
    'restore an archived chat': 'chat restore',
    'remove a queued message': 'chat cancel',
    'change provider in the middle of a turn': 'chat switch',
    'enable workers': 'worker enable',
    'change the default worker model': 'worker defaults set',
    'undo the last change': 'undo',
    'which tools can this agent use': 'capabilities',
    'where did this setting come from': 'settings describe',
    'tell me when my worker has finished': 'events watch',
}.items():
    case('discovery', 'find-' + command.replace(' ', '-'), 'An agent knows an intent but not the command',
         'Search app find for “' + question + '”', 'A top result explains how to run and verify atelier ' + command,
         lambda q=question, cmd=command: find(q, cmd))


item('parity', 'Keep UI and CLI capabilities in one catalogue. Enforce executable coverage for actions and reads, supported provider fields, generated help and guidance. Fail CI on omissions, invalid mappings or false success.')


def catalogue(key):
    commands = json.loads(offline('commands', '--json'))
    agent = [e for e in commands if e['audience'] == 'agent']
    if key in ('json', 'exitCodes', 'inputs', 'outputs', 'permissions', 'recovery', 'example'):
        for e in agent:
            value = e.get(key)
            if key == 'example':
                need(value and '--json' in value and e.get('guide'), 'Missing JSON example or guidance for ' + e['path'])
            elif key == 'json':
                need(value is True or '--json' in e['args'], 'No JSON mode for ' + e['path'])
            else:
                need(key in e and value is not None, f'{e["path"]} lacks {key}')
        return
    controls = json.loads(offline('app', 'controls', '--json'))
    if key == 'ui':
        # Compare the generated UI inventory with the live CLI, in both directions.
        manifest = ROOT / 'src/workbench/capabilities.generated.json'
        need(manifest.is_file(), 'No generated UI capability inventory')
        ui = json.loads(manifest.read_text())
        assert ui
        eq(sorted(ui, key=lambda c: c['id']), sorted(controls, key=lambda c: c['id']))
    elif key == 'fields':
        ids = {c['id'] for c in controls}
        from operations import SETTINGS
        for scope, group in SETTINGS.items():
            for field in group:
                need('setting.' + field in ids, f'{scope} field {field} is not individually discoverable')
    elif key == 'providers':
        for control in controls:
            if control['id'].startswith('section.') and 'account' in control['summary'] and 'provider' not in control['id']:
                if 'MCP' in control['summary']:
                    need(control.get('fields'), control['id'] + ' lacks provider fields')
                    for opt in control['fields']:
                        assert opt['read'] and (opt['write'] or opt['readOnlyReason'])
        assert any(c.get('fields') for c in controls)
    elif key == 'protected':
        for c in controls:
            for a in c['actions']:
                if a['actor'] != 'agent':
                    need(a.get('reason') and a.get('resume'), c['id'] + ' lacks a personal action reason or resume path')
    elif key == 'reads':
        for c in controls:
            need(c.get('read'), 'No CLI read for ' + c['id'])
            assert c['read'].startswith('atelier ') and not c['read'].startswith('atelier app show')
    elif key == 'actions':
        for c in controls:
            for action in c['actions']:
                if action['actor'] == 'agent':
                    need(action.get('verify') and action.get('outputs'), 'Missing readback for ' + c['id'])
                    assert any(action['command'].split()[1:1+len(cmd['path'].split())] == cmd['path'].split() for cmd in agent)


for key, goal in dict(json='Every agent command has JSON output', exitCodes='Exit codes are machine-readable',
                      inputs='All command inputs are described', outputs='Every result schema is available',
                      permissions='All commands declare their permissions', recovery='Failure recovery is discoverable',
                      example='All agent commands have a JSON example and a guidance reference',
                      ui='The generated UI and runtime inventories agree in both directions',
                      fields='All settings in the UI inventory are individually discoverable',
                      providers='Provider-specific fields have CLI reads and writes or a read-only explanation',
                      protected='Personal actions explain why and how to resume',
                      reads='Every control has a direct machine-readable query',
                      actions='Every agent action names its executable command and a readback').items():
    case('parity', 'parity-' + key.lower(), 'The installed command and control catalogues',
         'Check the full inventory for ' + key, goal, lambda k=key: catalogue(k))


def docs(command):
    candidates = [ROOT / 'docs/agent-workbench.md', ROOT / 'docs/agent-cli.md', ROOT / 'README.md']
    content = '\n'.join(path.read_text() for path in candidates if path.exists())
    need('atelier ' + command in content, 'No agent documentation for atelier ' + command)
    help_text = offline(*command.split(), '--help')
    assert 'atelier ' + command in help_text


for cmd in ('account recommend', 'provider list', 'review start', 'chat create', 'worker switch',
            'settings describe', 'preset save', 'permissions set', 'events watch', 'context', 'undo'):
    case('docs-updated', 'docs-' + cmd.replace(' ', '-'), 'An agent using the documented CLI',
         'Look up atelier ' + cmd + ' in the agent guide and CLI help',
         'The guide includes an example and the executable provides help for atelier ' + cmd,
         lambda c=cmd: docs(c), kind='structure')


def enforcement(key):
    # CI compares the UI inventory to the actual CLI. A controlled omission
    # must make the comparison fail and name the affected action or field.
    import subprocess
    audit = ROOT / 'scripts/check-cli-coverage.py'
    workflow = (ROOT / '.github/workflows/ci.yml').read_text()
    need(audit.is_file() and re.search(r'(?m)^\s*(?:run:\s*)?python3 scripts/check-cli-coverage\.py', workflow),
         'No continuous CLI coverage check')
    ui = json.loads((ROOT / 'src/workbench/capabilities.generated.json').read_text())
    commands = json.loads(offline('commands', '--json'))
    controls = json.loads(offline('app', 'controls', '--json'))

    def run():
        return subprocess.run(['python3', str(audit), '--stdin'], text=True, capture_output=True,
                              input=json.dumps(dict(ui=ui, commands=commands, controls=controls)), timeout=3)

    valid = run()
    assert valid.returncode == 0, valid.stderr
    target = next(c for c in controls if any(a['actor'] == 'agent' for a in c['actions']))
    action = next(a for a in target['actions'] if a['actor'] == 'agent')
    token = target['id']
    if key == 'action':
        target['actions'].remove(action)
    elif key == 'read':
        target.pop('read')
    elif key == 'verification':
        action.pop('verify')
    elif key == 'provider':
        target = next(c for c in controls if c.get('fields'))
        token = target['id']
        target['fields'].pop()
    elif key == 'setting':
        target = next(c for c in controls if c['id'].startswith('setting.'))
        token = target['id']
        controls.remove(target)
    else:
        entry = next(e for e in commands if e['path'] == 'account recommend')
        token = entry['path']
        if key == 'guidance':
            entry['guide'] = None
        elif key == 'command':
            commands.remove(entry)
    invalid = run()
    assert invalid.returncode != 0 and token in invalid.stdout + invalid.stderr, invalid


for defect in ('action', 'read', 'verification', 'setting', 'provider', 'guidance', 'command'):
    case('parity', 'ci-missing-' + defect, 'The real UI inventory, CLI controls and command list',
         'Remove one ' + defect + ' from the inputs to the CI coverage check',
         'CI accepts the original inventories and rejects the changed input, naming the mismatch',
         lambda d=defect: enforcement(d))

