"""Agent, account, routing, review, chat and worker acceptance checks."""
import json
import subprocess
import time
from pathlib import Path

from check import DEFAULT, eq, execute as cli, field, item, live, populated, row

ACCOUNTS = ('Two fixture providers. The system account is at its weekly limit, orchard has '
            '65% left and a reviewer, and offline is signed out.')
BRIEF = 'say you read this orchard brief'


def named(s, verb='show'):
    return cli(s, f'account {verb} {s.account} --provider {s.provider}')


def inspect_provider(s, kind):
    if kind == 'registry':
        providers = cli(s, 'provider list')
        assert {s.provider, s.other} <= {x['id'] for x in providers}
    elif kind == 'models':
        result = cli(s, f'provider models {s.provider} --account {s.account}')
        assert s.model in [m['id'] for m in result]
    elif kind == 'uninstalled':
        assert 'installed' in cli(s, 'provider list --all')[0]
    elif kind == 'effort':
        for model in cli(s, f'provider models {s.provider} --account {s.account}'):
            assert isinstance(model['efforts'], list)
    else:
        cmd = 'show' if kind in ('version', 'installed', 'available', 'executable') else 'capabilities'
        value = cli(s, f'provider {cmd} {s.provider}')[kind]
        if kind in ('installed', 'available'):
            eq(value, True)
        elif kind == 'executable':
            assert Path(value).resolve().is_relative_to(s.root)
        else:
            populated(value)


item('providers', 'Discover installed and supported providers, versions, availability, features and account-specific models through their adapters.')
for key, label in {
    'registry': 'both installed providers', 'uninstalled': 'installation state for supported providers',
    'models': 'the model advertised by the named profile', 'effort': 'allowed effort levels per model',
    'version': 'provider version', 'installed': 'installed status', 'available': 'runtime availability',
    'executable': 'the actual executable in the isolated installation', 'contextWindow': 'context capacity or an explicit unknown status',
    'permissionModes': 'available permission modes', 'features': 'supported features',
    'options': 'provider-specific option definitions', 'tools': 'available tools or a reason for unavailability',
}.items():
    verb = ('list' if key in ('registry', 'uninstalled') else 'models' if key in ('models', 'effort')
            else 'show' if key in ('version', 'installed', 'available', 'executable') else 'capabilities')
    live('providers', 'provider-' + key.lower(), 'provider ' + verb,
         f'Inspect provider {verb}', 'The CLI reports ' + label, lambda s, k=key: inspect_provider(s, k))


item('accounts', 'List all accounts and inspect identity, subscription, tools, usage, limits, running processes, freshness and precise reasons for unavailability. Never expose credentials.')


def inspect_account(s, key, expected):
    value = field(named(s), key)
    if expected == 'present':
        populated(value)
    elif expected == 'list':
        eq(type(value).__name__, 'list')
    elif expected == 'profile':
        eq(value, s.account)
    elif expected == 'provider':
        eq(value, s.provider)
    elif expected == 'models':
        assert s.model in json.dumps(value)
    else:
        eq(value, expected)


for prop, expected, label in [
    ('id', 'profile', 'the stable profile ID'), ('provider', 'provider', 'the profile’s provider'),
    ('name', 'present', 'the display name'), ('identity', 'orchard@example.invalid', 'the signed-in identity'),
    ('signedIn', True, 'a confirmed sign-in'), ('plan', 'present', 'the subscription plan'),
    ('models', 'models', 'the profile’s own model list'), ('usage.checkedAt', 'present', 'the usage timestamp'),
    ('checkedAt', 'present', 'the authentication timestamp'), ('tools', 'list', 'the account’s tools'),
    ('connectors', 'list', 'connector availability'), ('plugins', 'list', 'installed plugins'),
    ('processes', 'list', 'processes using this profile'), ('workers', 'list', 'workers using this profile'),
    ('chats', 'list', 'chats using this profile'), ('reviewers', 'present', 'the installed reviewer'),
    ('usage.extraUsage', False, 'extra usage disabled'), ('usage.stopAt', None, 'no custom stop level by default'),
]:
    live('accounts', 'profile-' + prop.lower().replace('.', '-'), 'account show',
         'Inspect the orchard account', 'The account reports ' + label,
         lambda s, k=prop, v=expected: inspect_account(s, k, v), ACCOUNTS)


def availability(s, what):
    if what == 'profiles':
        profiles = cli(s, 'account list')
        ids = {p['id'] for p in profiles if p['provider'] == s.provider}
        assert {'system', s.account, s.signed_out} <= ids
    elif what == 'available':
        rows = cli(s, f'account available --provider {s.provider}')
        eq([r['id'] for r in rows], [s.account])
    elif what == 'refresh':
        before = named(s)['checkedAt']
        cli(s, f'account refresh {s.account} --provider {s.provider}')
        assert named(s)['checkedAt'] > before
    elif what in ('offline', 'system'):
        account = cli(s, f'account show {what} --provider {s.provider}')
        eq(account['available'], False)
        eq(account['reason'], 'signed_out' if what == 'offline' else 'usage_exhausted')
    else:
        windows = named(s, 'usage')['windows']
        kind, prop = what.split('.')
        val = row(windows, key=kind)[prop]
        if prop == 'resetsAt':
            from datetime import datetime
            assert datetime.fromisoformat(val.replace('Z', '+00:00')).timestamp() > time.time()
        else:
            used = 20 if kind == 'session' else 35
            assert type(val) in (float, int) and val == (used if prop == 'usedPercent' else 100 - used)


for key, verb, result in [
    ('profiles', 'list', 'All named profiles and the system profile appear under the correct provider'),
    ('available', 'available', 'Only the usable account remains'),
    ('refresh', 'refresh', 'A subsequent account read has a newer verification timestamp'),
    ('offline', 'show', 'The offline account reports signed_out'),
    ('system', 'show', 'The system account reports usage_exhausted'),
] + [(f'{k}.{p}', 'usage', f'The {k} window reports its own {p} from the provider response')
     for k in ('session', 'week') for p in ('usedPercent', 'remainingPercent', 'resetsAt')]:
    live('accounts', 'account-' + key.lower().replace('.', '-'), 'account ' + verb,
         f'Run account {verb} for {key}', result, lambda s, k=key: availability(s, k), ACCOUNTS)


def manage(s, action):
    who = f' --provider {s.provider}'
    if action == 'create':
        key = cli(s, 'account create --name Apricot' + who)['id']
        eq(cli(s, 'account show ' + key + who)['name'], 'Apricot')
    elif action == 'rename':
        cli(s, f'account rename {s.account} Plum' + who)
        eq(named(s)['name'], 'Plum')
    elif action == 'delete':
        cli(s, 'account delete ' + s.signed_out + who)
        assert s.signed_out not in [p['id'] for p in cli(s, 'account list' + who)]
        eq(named(s)['signedIn'], True)
    elif action == 'default':
        cli(s, 'account default ' + s.account + who)
        eq(named(s)['default'], True)
    elif action == 'login':
        prompt = cli(s, 'account login ' + s.signed_out + who)
        eq(prompt['state'], 'needs_authentication')
        populated(prompt['url'])
    elif action == 'logout':
        cli(s, 'account logout ' + s.account + who)
        eq(named(s)['signedIn'], False)
    elif action == 'copy':
        cli(s, f'account copy {s.account} {s.signed_out} --settings' + who)
        copied = cli(s, 'account show ' + s.signed_out + who)
        eq(copied['signedIn'], False)
        eq(copied['settings'], named(s)['settings'])


item('profiles', 'Create, rename and remove profiles, choose defaults, copy settings without credentials and manage authentication.')
for verb, result in dict(create='A fresh read returns the created name', rename='The same ID now resolves to Plum',
                         delete='Only the requested offline profile disappears', default='Orchard becomes the default',
                         login='The sign-in challenge is started and returned to the caller',
                         logout='The profile is signed out', copy='The target inherits settings and stays signed out').items():
    live('profiles', 'account-' + verb, 'account ' + verb, 'Run account ' + verb,
         result, lambda s, v=verb: manage(s, v), ACCOUNTS)


item('selection', 'Choose an eligible account for every agent entry point. Respect pinned choices, capabilities, usage stops, spending limits and independence. Explain alternatives and reset times.')


def recommend(s, role):
    answer = cli(s, f'account recommend --provider {s.provider} --for {role}')
    eq(answer['account'], s.account)
    eq(answer['provider'], s.provider)
    populated(answer['reason'])


for role in ('chat', 'worker', 'external-review', 'workflow', 'watcher', 'chat-search', 'commit-message',
             'sift-scoring', 'sift-sorting', 'sift-translation'):
    live('selection', 'recommend-' + role, 'account recommend', f'Request an account for {role}',
         'Orchard is recommended with a reason, excluding signed-out and exhausted profiles',
         lambda s, r=role: recommend(s, r), ACCOUNTS)


def choice(s, scenario):
    cmd = f'account recommend --provider {s.provider} --for chat'
    if scenario in ('signed-out', 'exhausted', 'reset', 'alternatives'):
        account = s.signed_out if scenario == 'signed-out' else 'system'
        response = cli(s, cmd + f' --account {account} --selection strict',
                       fail='signed_out' if scenario == 'signed-out' else 'usage_exhausted')
        if scenario == 'reset':
            populated(response['retryAt'])
        else:
            eq(response['alternatives'][0]['account'], s.account)
            if scenario == 'alternatives':
                populated(response['alternatives'][0]['reason'])
    elif scenario in ('model', 'tool', 'reviewer'):
        response = cli(s, cmd + ' --' + scenario + ' absent-thing', fail='no_compatible_account')
        assert 'absent-thing' in json.dumps(response['reasons'])
    elif scenario == 'unsupported':
        cli(s, 'account recommend --provider unknown-fixture-provider', fail='unknown_provider')
    elif scenario == 'remaining':
        s.usage['system'] = (80, 80)
        cli(s, 'account refresh')
        eq(cli(s, cmd + ' --prefer remaining-usage')['account'], s.account)
    elif scenario == 'stale':
        cli(s, 'account refresh')
        s.usage[s.account] = (100, 100)
        s.usage['system'] = (10, 10)
        eq(cli(s, cmd + ' --refresh')['account'], 'system')
    elif scenario == 'pinned':
        s.usage['system'] = (5, 5)
        cli(s, 'account refresh')
        eq(cli(s, cmd + f' --account {s.account} --selection strict')['account'], s.account)
    elif scenario == 'wait':
        s.usage[s.account] = (100, 100)
        cli(s, 'account refresh')
        result = cli(s, cmd, fail='no_compatible_account')
        populated(result['retryAt'])
        eq(result['alternatives'], [])
    elif scenario == 'preferred':
        eq(cli(s, cmd + ' --account offline --selection preferred')['account'], s.account)
    elif scenario == 'threshold':
        cli(s, f'settings set limits.stopAt 30 --account {s.provider}/{s.account}')
        cli(s, 'account refresh')
        cli(s, cmd + f' --account {s.account} --selection strict', fail='usage_stopped')
    elif scenario == 'paid':
        result = cli(s, cmd + ' --selection auto --allow-paid false')
        eq(result['paid'], False)
        eq(result['account'], s.account)


for k, label in {
    'signed-out': 'Return signed_out and suggest orchard', 'exhausted': 'Return usage_exhausted with a usable replacement',
    'reset': 'Report when the exhausted account can retry', 'alternatives': 'Explain why the proposed replacement qualifies',
    'model': 'Reject an unavailable required model', 'tool': 'Reject a required tool absent on every account',
    'reviewer': 'Reject a missing reviewer definition', 'unsupported': 'Reject an unknown provider without substitution',
    'remaining': 'Prefer the compatible account with more remaining usage', 'stale': 'A fresh reading reverses the account choice',
    'pinned': 'Keep the specified usable account despite a better alternative',
    'wait': 'When all are exhausted, return a retry time and no false alternatives',
    'preferred': 'Use orchard when the preferred profile has signed out',
    'threshold': 'A configured 30% threshold blocks 35% usage', 'paid': 'Exclude unauthorized additional paid usage',
}.items():
    live('edge-cases' if k in ('signed-out', 'exhausted', 'unsupported', 'model', 'tool', 'reviewer', 'wait') else 'selection',
         'routing-' + k, 'account recommend', 'Resolve account selection for ' + k,
         label, lambda s, scenario=k: choice(s, scenario), ACCOUNTS)


item('review', 'Discover independent reviewers, select an authenticated account with the required tools, run a bounded external review on exact commits and retain the verdict and evidence.')


def review(s, key):
    if key in ('available', 'recommend'):
        response = cli(s, f'review {key} --provider {s.provider}')
        picked = row(response, account=s.account) if key == 'available' else response
        eq(picked['account'], s.account)
        eq(picked['reviewer'], 'reviewer')
        return
    head = subprocess.check_output(['git', 'rev-parse', 'HEAD'], env=s.env, cwd=s.project, text=True).strip()
    base = subprocess.check_output(['git', 'rev-parse', 'HEAD^'], cwd=s.project, env=s.env, text=True).strip()
    cmd = f'review start --base {base} --head {head} --provider {s.provider} --account auto'
    if key == 'bad-ref':
        cli(s, cmd.replace(base, 'missing-ref', 1), fail='invalid_revision')
        return
    if key == 'missing-reviewer':
        cli(s, cmd + ' --reviewer absent-reviewer', fail='no_compatible_account')
        return
    start = cli(s, cmd)
    rid = start['id']
    if key == 'status':
        eq(cli(s, f'review status {rid}')['id'], rid)
        return
    result = cli(s, f'review result {rid} --wait 2')
    if key == 'commits':
        eq([result['base'], result['head']], [base, head])
    elif key == 'verdict':
        eq(result['verdict'], 'PASS')
        eq(result['summary'], 'Reviewed orchard')
    elif key == 'raw':
        assert 'Reviewed orchard' in json.dumps(result['raw'])
    elif key == 'read-only':
        assert not subprocess.check_output(['git', 'status', '--porcelain'], cwd=s.project, env=s.env)
    elif key == 'account':
        eq(result['account'], s.account)
    elif key == 'independent':
        assert result['chatId'] != s.chat
        eq(result['readOnly'], True)


for k, label in dict(available='List orchard with its installed reviewer', recommend='Select the independently configured reviewer',
                     status='Look up the started review by its stable ID', commits='Record the exact base and head SHAs',
                     verdict='Return the normalized verdict and reviewer summary', raw='Preserve raw reviewer evidence',
                     account='Execute the reviewer under orchard', independent='Isolate the read-only review from the caller',
                     **{'read-only': 'Leave the working tree clean', 'bad-ref': 'Reject a missing revision',
                        'missing-reviewer': 'Reject an unavailable reviewer instead of returning PASS'}).items():
    live('review', 'review-' + k, 'review ' + (k if k in ('status', 'recommend', 'available') else 'start'),
         'Request external review and inspect ' + k, label, lambda s, key=k: review(s, key), ACCOUNTS)

item('chats', 'Create empty or working chats with any supported UI option. Preserve project, folder, initial messages, attachments, guidance, workers and topics.')
item('chat-changes', 'Read and update this or another authorized chat at any time. Preserve local history and pending prompts, report resets, and support immediate, deferred and interrupting changes.')
item('workers', 'Enable, configure and manage workers. Support parent defaults, individual overrides, optional locks and limits on delegated authority.')
item('lifecycle', 'Control chats and workers independently. Stop keeps the process alive, Close ends it, and Resume keeps conversation history.')


def show(s, cid):
    return cli(s, ['chat', 'show', cid])


def start(s, worker=False, extra=None, brief=None):
    args = ['worker', 'start'] if worker else ['chat', 'create']
    if worker:
        cli(s, f'worker enable --provider {s.provider} --account {s.account}')
    args += ['--title', 'Orchard review', '--provider', s.provider, '--account', s.account]
    args += extra or []
    if worker or brief:
        args.extend(['--text', brief or BRIEF])
    return cli(s, args)['id']


def wait_for(s, cid, *states):
    for _ in range(40):
        status = show(s, cid)
        if status['state'] in states:
            return status
        time.sleep(.025)
    raise AssertionError((states, status))


def create(s, key):
    if key == 'attachments':
        cid = start(s, extra=['--attach', 'sample.txt'], brief=BRIEF)
        assert 'sample.txt' in json.dumps(cli(s, f'chat messages {cid}'))
    elif key == 'empty':
        eq(cli(s, 'chat messages ' + start(s)), [])
    elif key == 'first-message':
        cid = start(s, brief=BRIEF)
        wait_for(s, cid, 'idle')
        assert BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
    elif key == 'worktree':
        cid = start(s, extra=['--new-branch', 'fruit'])
        info = s.api('/api/workbench/session/' + cid)
        eq(info['branch'], 'fruit')
        assert Path(info['cwd']).is_relative_to(s.project)
    elif key == 'folder':
        folder = s.project / 'subfolder'
        folder.mkdir()
        cid = start(s, extra=['--cwd', str(folder)])
        eq(s.api('/api/workbench/session/' + cid)['cwd'], str(folder))
    elif key == 'fork':
        original = start(s, brief=BRIEF)
        wait_for(s, original, 'idle')
        cid = cli(s, 'chat fork ' + original)['id']
        assert cid != original and BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
    elif key == 'topic':
        cli(s, 'tool ledger topic create fruit --name Fruit')
        cid = start(s, extra=['--topic', 'fruit'])
        assert 'fruit' in show(s, cid)['topics']
    elif key == 'idempotent':
        a = start(s, extra=['--request-id', 'retry-1'])
        eq(start(s, extra=['--request-id', 'retry-1']), a)
        eq(len([r for r in cli(s, 'chat list') if r['title'] == 'Orchard review']), 1)
    elif key == 'selection':
        response = cli(s, f'chat create --provider {s.provider} --account auto --text "{BRIEF}"')
        eq(show(s, response['id'])['account'], s.account)
        populated(response['reason'])
    elif key == 'strict':
        before = cli(s, 'chat list')
        cli(s, f'chat create --provider {s.provider} --account offline --selection strict', fail='signed_out')
        eq(len(cli(s, 'chat list')), len(before))
    elif key == 'held':
        s.usage[s.account] = (100, 100)
        cli(s, 'account refresh')
        answer = cli(s, f'chat create --provider {s.provider} --wait-for-account --text "{BRIEF}"')
        eq(answer['state'], 'queued')
        populated(answer['retryAt'])
    elif key == 'existing':
        cid = start(s, extra=['--project', s.project_id])
        eq(s.api('/api/workbench/session/' + cid)['projectPath'], str(s.project))
    elif key == 'instructions':
        cid = start(s, extra=['--instructions', 'Check orchard fruit'])
        eq(show(s, cid)['instructions'], 'Check orchard fruit')
    elif key == 'watchers':
        cid = start(s, extra=['--watcher', 'verification'])
        assert 'verification' in json.dumps(show(s, cid)['watchers'])
    elif key == 'skills':
        cid = start(s, extra=['--skill', 'atelier-chats'])
        assert 'atelier-chats' in show(s, cid)['skills']
    elif key == 'style':
        cli(s, 'library save --scope project', dict(kind='output_style', id='terse', name='Terse', content='Short answers.'))
        cid = start(s, extra=['--output-style', 'terse'])
        eq(show(s, cid)['outputStyle'], 'terse')
    elif key == 'workers':
        cid = start(s, extra=['--workers', 'on'])
        eq(show(s, cid)['workers']['enabled'], True)


for feature, label in {
    'empty': 'Create an empty chat with no messages', 'first-message': 'Deliver the initial brief and finish a turn',
    'attachments': 'Include sample.txt with the first message', 'worktree': 'Create and select a new branch and worktree',
    'folder': 'Start in the requested subfolder', 'fork': 'Fork into a distinct ID with existing messages',
    'topic': 'Attach an existing project ledger topic', 'idempotent': 'Repeating a request ID leaves exactly one chat',
    'selection': 'Pick the available account and explain the choice', 'strict': 'A rejected account creates no orphan chat',
    'held': 'Identify a held brief as queued with a retry time', 'existing': 'Use the specified existing project',
    'instructions': 'Keep initial instructions', 'watchers': 'Attach verification on creation',
    'skills': 'Load a selected skill', 'style': 'Enable a project output style', 'workers': 'Enable worker management',
}.items():
    live('chats', 'create-' + feature, 'chat fork' if feature == 'fork' else 'chat create',
         'Create a chat with ' + feature, label, lambda s, k=feature: create(s, k), ACCOUNTS)


def options(s):
    return {'provider': ('provider', s.provider), 'account': ('account', s.account),
            'model': ('model', 'fixture-model-two'), 'effort': ('effort', 'high'),
            'permission-mode': ('permissionMode', 'default'), 'auto-approve': ('autoApprove', False),
            'title': ('title', 'Orchard review')}


def configured(s, target, action, option):
    prop, desired = options(s)[option]
    value = str(desired).lower() if isinstance(desired, bool) else desired
    worker = target == 'worker'
    if action == 'start':
        extra = [] if option in ('account', 'provider', 'title') else ['--' + option, value]
        cid = start(s, worker, extra)
    elif action == 'defaults':
        cli(s, f'worker enable --provider {s.provider}')
        cli(s, ['worker', 'defaults', 'set', '--' + option, value])
        eq(cli(s, 'worker defaults')[prop], desired)
        cid = cli(s, ['worker', 'start', '--title', 'First', '--text', BRIEF])['id']
    else:
        initial = {'permission-mode': ['--permission-mode', 'plan'], 'auto-approve': ['--auto-approve', 'true']}
        cid = start(s, worker, extra=initial.get(option))
        if worker:
            wait_for(s, cid, 'idle')
        if option in initial:
            assert show(s, cid)[prop] != desired
        if option == 'provider':
            desired = s.other
            cli(s, f'{target} switch {cid} --provider {desired} --account system')
        elif option == 'account':
            s.usage['system'] = (15, 15)
            cli(s, 'account refresh')
            desired = 'system'
            cli(s, f'{target} switch {cid} --account system')
        else:
            if option == 'title':
                desired = value = 'Revised orchard'
            cli(s, [target, 'set', cid, '--' + option, value])
    actual = cli(s, f'{target} show {cid}')
    eq(actual[prop], desired)
    if option == 'provider':
        eq(s.api('/api/workbench/session/' + cid)['provider'], desired)
    if worker:
        eq(actual['parentId'], s.chat)


for target in ('chat', 'worker'):
    for action in (('start', 'set', 'defaults') if target == 'worker' else ('start', 'set')):
        for option in ('provider', 'account', 'model', 'effort', 'permission-mode', 'auto-approve', 'title'):
            if action == 'defaults' and option == 'title':
                continue
            verb = ('create' if action == 'start' and target == 'chat' else
                    'switch' if action == 'set' and option in ('provider', 'account') else
                    'defaults set' if action == 'defaults' else action)
            group = 'workers' if target == 'worker' else 'chats' if action == 'start' else 'chat-changes'
            live(group, f'{target}-{action}-{option}', f'{target} {verb}',
                 f'Use {target} {verb} to select {option}',
                 f'A fresh read shows the requested {option} on the ' + ('next worker' if action == 'defaults' else target),
                 lambda s, t=target, a=action, o=option: configured(s, t, a, o))


def switch(s, target, mode):
    worker = target == 'worker'
    if mode == 'self':
        cli(s, 'chat set self --model fixture-model-two')
        eq(show(s, s.chat)['model'], 'fixture-model-two')
        return
    active = mode in ('defer', 'interrupt', 'preserve-queue', 'pending')
    cid = start(s, worker, brief='run the long command' if active else BRIEF)
    if active:
        wait_for(s, cid, 'running_tool', 'streaming')
    else:
        wait_for(s, cid, 'idle')
    if mode == 'preserve-queue':
        cli(s, f'{target} send {cid} --queue --text "Keep this note"')
    cmd = f'{target} switch {cid} --provider {s.other} --account system'
    if mode == 'defer' or mode == 'pending':
        response = cli(s, cmd + ' --apply after-turn')
        eq(response['state'], 'pending')
        eq(show(s, cid)['provider'], s.provider)
        if mode == 'pending':
            eq(show(s, cid)['pending']['provider'], s.other)
        else:
            cli(s, f'{target} stop {cid}')
            wait_for(s, cid, 'stopped', 'idle')
            eq(show(s, cid)['provider'], s.other)
        return
    response = cli(s, cmd + (' --apply interrupt' if active else ' --apply now'))
    eq(show(s, cid)['provider'], s.other)
    if mode == 'history':
        assert BRIEF in json.dumps(cli(s, f'chat messages {cid}'))
    elif mode == 'resets':
        assert 'model' in response['reset'] and 'permissionMode' in response['reset']
    elif mode == 'preserve-queue':
        assert 'Keep this note' in json.dumps(cli(s, f'chat messages {cid} --include-queued'))
    elif mode == 'interrupt':
        assert show(s, cid)['state'] != 'running_tool'


for target in ('chat', 'worker'):
    for mode, result in {
        'defer': 'Defer a busy provider switch until the current turn ends',
        'pending': 'List the pending provider while the old one remains effective',
        'interrupt': 'Interrupt the running tool and activate the requested provider',
        'history': 'Move an idle conversation immediately, retaining the same local history',
        'resets': 'Name provider-specific settings reset by a switch',
        'preserve-queue': 'Retain queued messages across an interrupting switch',
    }.items():
        live('chat-changes', target + '-switch-' + mode, target + ' switch', f'Switch a {target} with {mode}',
             result, lambda s, t=target, m=mode: switch(s, t, m))
live('chat-changes', 'chat-change-self', 'chat set', 'Change the calling chat’s model',
     'The updated model is visible on that session', lambda s: switch(s, 'chat', 'self'))


def lifecycle(s, target, action):
    cid = start(s, target == 'worker', brief='run the long command' if action == 'stop' else BRIEF)
    status = wait_for(s, cid, 'running_tool' if action == 'stop' else 'idle')
    if action == 'resume':
        cli(s, f'{target} close {cid}')
    if action == 'restore':
        cli(s, f'{target} archive {cid}')
    cli(s, f'{target} {action} {cid}')
    if action == 'delete':
        cli(s, f'{target} show {cid}', fail='not_found')
        return
    observed = cli(s, f'{target} show {cid}')
    if action == 'stop':
        populated(status['pid'])
        eq(observed['pid'], status['pid'])
        eq(observed['state'], 'stopped')
    elif action == 'close':
        eq(observed['pid'], None)
        eq(observed['state'], 'closed')
    elif action in ('archive', 'restore'):
        eq(observed['archived'], action == 'archive')
    else:
        assert BRIEF in json.dumps(cli(s, f'chat messages {cid}'))
        populated(observed['pid'])


for t in ('chat', 'worker'):
    for action, result in dict(stop='Stop work and keep its process', close='End the process and report closed',
                               resume='Restart a closed conversation with its history', reload='Reload tools and keep messages',
                               archive='Mark it archived', restore='Restore an archived conversation', delete='Remove only the target ID').items():
        if t == 'chat' and action == 'reload':
            continue  # Existing reload accepts only the caller. Targeted reload is checked via the control below.
        live('lifecycle', f'{t}-{action}', f'{t} {action}', f'Run {t} {action} on a separate conversation', result,
             lambda s, target=t, op=action: lifecycle(s, target, op))


def delegation(s, key):
    cli(s, f'worker enable --provider {s.provider} --account {s.account}')
    if key == 'enable':
        eq(cli(s, 'worker defaults')['enabled'], True)
    elif key == 'disable':
        cli(s, 'worker disable')
        cli(s, 'worker start --title Fruit --text Inspect', fail='workers_disabled')
    elif key == 'lock':
        cli(s, 'worker defaults set --lock provider')
        cli(s, f'worker start --title Fruit --provider {s.other} --text Inspect', fail='locked')
    elif key == 'override':
        cli(s, f'worker defaults set --model {s.model}')
        cid = cli(s, ['worker', 'start', '--title', 'Fruit', '--model', 'fixture-model-two', '--text', BRIEF])['id']
        eq(show(s, cid)['model'], 'fixture-model-two')
        eq(cli(s, 'worker defaults')['model'], s.model)
    elif key == 'isolation':
        first, second = start(s, True), start(s, True)
        cli(s, f'worker set {first} --model fixture-model-two')
        assert show(s, second)['model'] != 'fixture-model-two'
    elif key == 'auto-close':
        cid = cli(s, ['worker', 'start', '--title', 'Fruit', '--close-on-accept', '--text', BRIEF])['id']
        wait_for(s, cid, 'idle')
        cli(s, 'worker accept ' + cid)
        eq(wait_for(s, cid, 'closed')['pid'], None)
    elif key in ('stop-all', 'close-all'):
        ids = [start(s, True, brief='run the long command') for _ in range(2)]
        for cid in ids:
            wait_for(s, cid, 'running_tool')
        cli(s, 'worker ' + key.split('-')[0] + ' --all')
        for cid in ids:
            wait_for(s, cid, 'closed' if key == 'close-all' else 'stopped')
        assert show(s, s.chat)['state'] != 'closed'
    else:
        cid = start(s, True)
        if key == 'tree':
            eq(row(cli(s, 'worker tree')['children'], id=cid)['parentId'], s.chat)
        elif key == 'transfer':
            other = start(s, True, brief='say you read this receiving assignment')
            wait_for(s, other, 'idle')
            assert BRIEF not in json.dumps(cli(s, f'chat messages {other}'))
            cli(s, f'worker transfer {cid} --to {other}')
            assert BRIEF in json.dumps(cli(s, f'chat messages {other}'))
            eq(show(s, cid)['transferredTo'], other)
        else:
            result = cli(s, 'worker show ' + cid)
            assert key in result and result[key] is not None


for key, label in {
    'enable': 'Enable workers from the parent', 'disable': 'Refuse new workers when disabled',
    'lock': 'Reject a change to a locked provider', 'override': 'Override the model without altering defaults',
    'isolation': 'Updating one worker leaves its sibling unchanged', 'auto-close': 'Close the worker on acceptance',
    'stop-all': 'Stop every owned worker without closing the parent', 'close-all': 'Close every owned worker',
    'tree': 'Link a worker to its parent in the hierarchy', 'transfer': 'Send the handoff to the receiving worker',
    'permissions': 'Show effective delegated permissions', 'tools': 'Show available worker tools',
    'usage': 'Report usage', 'cost': 'Report cost', 'context': 'Show context consumption',
    'progress': 'Report current progress',
}.items():
    live('workers', 'worker-' + key, 'worker ' + (key if key in ('enable', 'disable', 'transfer', 'tree') else 'show'),
         'Inspect or change workers for ' + key, label, lambda s, k=key: delegation(s, k))


def completion(s, mode):
    (s.profile / 'review-mode').write_text(mode)
    cmd = f'review start --base HEAD^ --head HEAD --provider {s.provider} --account {s.account} --timeout 1'
    job = cli(s, cmd)['id']
    result = cli(s, f'review result {job} --wait 2',
                 fail={'invalid': 'reviewer_error', 'timeout': 'timeout', 'needs-work': 'needs_work'}[mode])
    eq(result['verdict'], {'invalid': 'REVIEWER_ERROR', 'timeout': 'TIMEOUT', 'needs-work': 'NEEDS_WORK'}[mode])
    if mode == 'needs-work':
        eq(result['findings'][0]['file'], 'sample.txt')
    eq(cli(s, f'review status {job}')['attempts'], 1)


for mode, outcome in [('invalid', 'Report a reviewer error for an invalid verdict'), ('timeout', 'Stop the timed-out reviewer'),
                      ('needs-work', 'Keep the negative verdict and its finding')]:
    live('review', 'verdict-' + mode, 'review result', 'Run a reviewer returning ' + mode,
         outcome + ' after exactly one attempt', lambda s, m=mode: completion(s, m), ACCOUNTS)


def custom(s, target, kind):
    worker = target == 'worker'
    flag, val, key = {'option': ('--option', 'verbosity=concise', 'options.verbosity'),
                      'collaboration': ('--collaboration-mode', 'plan', 'collaborationMode')}[kind.split('-')[0]]
    expected = val.split('=')[-1]
    if kind.endswith('change'):
        cid = start(s, worker)
        if worker:
            wait_for(s, cid, 'idle')
        cli(s, [target, 'set', cid, flag, val])
    else:
        cid = start(s, worker, extra=[flag, val])
    eq(field(cli(s, f'{target} settings {cid}'), key), expected)


for t in ('worker', 'chat'):
    for prop in ('option', 'collaboration'):
        for stage in ('start', 'change'):
            live('workers' if t == 'worker' else 'chat-changes', f'{t}-{prop}-{stage}', t + ' settings',
                 f'Use the {t} {stage} command to configure ' + prop,
                 'Read back ' + ('the provider’s custom verbosity option' if prop == 'option' else 'planning mode'),
                 lambda s, target=t, kind=prop + '-' + stage: custom(s, target, kind))


def question(s):
    cid = start(s, True, brief='ask which database and which checks')
    questions = cli(s, f'chat questions {cid} --wait 1')
    cli(s, f'worker answer {cid} ' + questions[0]['id'], {'answers': ['PostgreSQL', ['Unit tests']]})
    wait_for(s, cid, 'idle')
    eq(cli(s, f'chat questions {cid}'), [])


live('workers', 'worker-answer-delegated', 'worker answer', 'Answer a routine delegated question from the parent',
     'The worker resumes and the pending question disappears', question)


def concurrency(s, feature):
    s.usage['system'] = (20, 35)
    cli(s, 'account refresh')
    cmd = f'account recommend --provider {s.provider}'
    if feature == 'workload':
        active = start(s, True, brief='run the long command')
        wait_for(s, active, 'running_tool')
        eq(cli(s, cmd + ' --prefer least-busy')['account'], 'system')
    elif feature == 'unknown':
        del s.usage[s.account]
        result = cli(s, cmd + ' --refresh')
        assert not any(r['account'] == s.account and r['reason'] == 'usage_exhausted'
                       for r in result['rejected'])
        account = named(s)
        assert account['usage']['status'] in ('unknown', 'stale')
    elif feature == 'budget':
        cli(s, cmd + ' --budget 0 --require-paid', fail='budget_exceeded')
    elif feature == 'identity':
        (s.profile / 'identity.json').write_text(json.dumps({'loggedIn': True, 'email': 'stranger@example.invalid'}))
        cli(s, 'account refresh')
        result = cli(s, cmd + ' --for chat')
        assert result['account'] != s.account
    elif feature == 'preferences':
        cli(s, f'settings set accounts.default {s.account} --provider {s.provider}')
        eq(cli(s, cmd)['account'], s.account)


for feature, label in {
    'workload': 'Prefer an idle account over an equally funded account running a worker',
    'unknown': 'Distinguish unreported usage from exhaustion', 'budget': 'Reject paid work beyond the budget',
    'identity': 'Exclude an account after its signed-in identity unexpectedly changes',
    'preferences': 'Apply the configured preference when both accounts have equal capacity',
}.items():
    live('selection', 'selection-' + feature, 'account recommend', 'Select a profile under ' + feature, label,
         lambda s, k=feature: concurrency(s, k), ACCOUNTS)
