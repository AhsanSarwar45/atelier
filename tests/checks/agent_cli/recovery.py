"""Recovery, event delivery, delegated permissions and reversible changes."""
from contextlib import contextmanager
from datetime import datetime
from pathlib import Path
import json
import time

from check import eq, execute as cli, item, live, populated, row
from agents import ACCOUNTS, BRIEF, show, start, wait_for
from sandbox import identity


item('recovery', 'Diagnose failures and recover on an eligible account, with preserved context, bounded retries and no duplicate work.')


def recover(s, scenario):
    if scenario in ('signed-out', 'exhausted'):
        account = s.signed_out if scenario == 'signed-out' else 'system'
        started = cli(s, ['chat', 'create', '--text', BRIEF, '--provider', s.provider,
                          '--account', account, '--selection', 'preferred'])
        cid = started['id']
        eq(wait_for(s, cid, 'idle')['account'], s.account)
        eq([m['text'] for m in cli(s, 'chat messages ' + cid) if m['role'] == 'user'], [BRIEF])
    elif scenario == 'reset':
        s.usage[s.account] = (22, 100)
        cli(s, 'account refresh')
        entry = cli(s, ['chat', 'create', '--text', BRIEF, '--provider', s.provider, '--wait-for-account'])
        eq(entry['state'], 'queued')
        s.usage[s.account] = (22, 10)
        cli(s, 'account refresh')
        cid = entry['id']
        eq(wait_for(s, cid, 'idle')['account'], s.account)
        eq([m['text'] for m in cli(s, 'chat messages ' + cid) if m['role'] == 'user'], [BRIEF])
    elif scenario == 'model':
        proposal = cli(s, f'doctor --provider {s.provider} --model unavailable-model')
        eq(proposal['code'], 'model_unavailable')
        assert s.model in [r['model'] for r in proposal['alternatives']]
    elif scenario == 'provider':
        (s.root / 'bin' / s.other).unlink()
        answer = cli(s, f'doctor --provider {s.other}')
        eq(answer['code'], 'provider_missing')
        assert s.other in answer['nextCommand']
    elif scenario in ('connector', 'plugin'):
        answer = cli(s, f'doctor --{scenario} unavailable-service')
        eq(answer['code'], scenario + '_missing')
        assert 'unavailable-service' in answer['nextCommand']
        assert answer['nextCommand'].startswith('atelier ' + scenario + ' ')
    elif scenario == 'worktree':
        cid = start(s, extra=['--new-branch', 'fruit'])
        folder = Path(s.api('/api/workbench/session/' + cid)['cwd'])
        assert folder.resolve().is_relative_to(s.root.resolve()) and folder != s.project
        folder.rename(s.root / 'moved')
        cli(s, f'doctor --chat {cid} --fix')
        current = s.api('/api/workbench/session/' + cid)
        assert not current['folderMissing']
        assert (Path(current['cwd']) / 'sample.txt').is_file()
    elif scenario in ('worker', 'chat'):
        cid = start(s, scenario == 'worker', brief=BRIEF)
        wait_for(s, cid, 'idle')
        s.usage['system'] = (10, 10)
        s.usage[s.account] = (20, 100)
        cli(s, 'account refresh')
        cli(s, f'doctor --{scenario} {cid} --fix')
        eq(show(s, cid)['account'], 'system')
        assert BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
    elif scenario == 'resume':
        cid = start(s, brief=BRIEF)
        wait_for(s, cid, 'idle')
        cli(s, 'chat close ' + cid)
        cli(s, f'doctor --chat {cid} --resume')
        status = wait_for(s, cid, 'idle')
        populated(status['pid'])
        assert BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
    elif scenario == 'conflict':
        cid = start(s)
        previous = show(s, cid)['revision']
        cli(s, f'chat set {cid} --title Apricot')
        cli(s, f'chat set {cid} --model fixture-model-two --revision {previous} --retry-conflicts')
        current = show(s, cid)
        eq((current['model'], current['title']), ('fixture-model-two', 'Apricot'))
    elif scenario == 'locked':
        cid = start(s, extra=['--selection', 'strict'])
        s.usage[s.account] = (100, 100)
        cli(s, 'account refresh')
        reply = cli(s, f'doctor --chat {cid} --fix', fail='usage_exhausted')
        populated(reply['retryAt'])
        eq(show(s, cid)['account'], s.account)


for problem, expected in {
    'signed-out': 'Route a preferred signed-out account to orchard and deliver the brief once',
    'exhausted': 'Route an exhausted account to orchard and deliver the brief once',
    'reset': 'Resume the same queued chat exactly once when capacity returns',
    'model': 'Suggest a supported alternative model for the selected provider',
    'provider': 'Identify a removed provider executable and report its repair command',
    'connector': 'Name the missing connector and a matching CLI recovery command',
    'plugin': 'Name the missing plugin and a matching CLI recovery command',
    'worktree': 'Recover a missing working folder with the tracked sample file',
    'chat': 'Move an exhausted chat to a usable account without losing messages',
    'worker': 'Move an exhausted worker to a usable account without losing the brief',
    'resume': 'Reopen an interrupted conversation with a process and its original context',
    'conflict': 'Retry a stale model patch without overwriting a newer chat title',
    'locked': 'Keep a strictly pinned account and report when it can retry',
}.items():
    verb = 'chat create' if problem in ('signed-out', 'exhausted', 'reset') else 'chat set' if problem == 'conflict' else 'doctor'
    live('recovery', 'recover-' + problem, verb, 'Run recovery for ' + problem,
         expected, lambda s, k=problem: recover(s, k), ACCOUNTS)


item('subscriptions', 'Wait for completion, failures, blocked work, account resets, authentication and settings changes. Resume subscriptions from a cursor without polling.')


def events(s, scenario):
    if scenario == 'chat-wait':
        cid = start(s, brief=BRIEF)
        result = cli(s, f'chat wait {cid} --timeout 2')
        eq((result['id'], result['state']), (cid, 'idle'))
        assert BRIEF in json.dumps(cli(s, 'chat messages ' + cid))
        return
    if scenario == 'account-wait':
        result = cli(s, f'account wait {s.account} --provider {s.provider} --available --timeout 1')
        eq((result['id'], result['available']), (s.account, True))
        return
    if scenario == 'timeout':
        cli(s, f'account wait system --provider {s.provider} --available --timeout 1', fail='timeout')
        return

    cursor = cli(s, 'events cursor')['cursor']
    if scenario == 'authentication':
        identity(s.profile.parent / s.signed_out, s.signed_out)
        cli(s, 'account refresh')
        event_type, target = 'account.signed_in', s.signed_out
    elif scenario == 'usage':
        cli(s, 'account refresh')
        s.usage['system'] = (10, 20)
        cli(s, 'account refresh')
        event_type, target = 'account.available', 'system'
    elif scenario == 'worker':
        target = start(s, True)
        event_type = 'worker.completed'
    elif scenario == 'blocked':
        target = start(s, brief='ask which database and which checks')
        event_type = 'chat.blocked'
    elif scenario == 'workflow':
        cli(s, 'workflow save', dict(id='fruit', name='Fruit', enabled=True, trigger=dict(kind='manual'),
                                     agent=dict(provider=s.provider), stages=[
                                         dict(id='inspect', kind='command', name='Inspect', prompt='git status', routes=[])]))
        target = cli(s, 'workflow start fruit')['id']
        event_type = 'workflow.completed'
    elif scenario == 'failure':
        cli(s, 'workflow save', dict(id='fruit', name='Fruit', enabled=True, trigger=dict(kind='manual'),
                                     agent=dict(provider=s.provider), stages=[
                                         dict(id='read', kind='command', name='Read', prompt='cat absent-file', routes=[])]))
        target = cli(s, 'workflow start fruit')['id']
        event_type = 'workflow.blocked'
    else:
        target = s.chat
        cli(s, 'chat set self --title Plum')
        event_type = 'chat.changed'

    def next_event(after):
        result = cli(s, ['events', 'watch', '--type', event_type, '--after', str(after),
                         '--limit', '1', '--timeout', '2'])
        eq(len(result), 1)
        eq(result[0]['type'], event_type)
        eq(result[0]['target'], target)
        return result[0]

    event = next_event(cursor)
    assert event['cursor'] != cursor
    if scenario == 'failure':
        eq(event['stage'], 'read')
        populated(event['error'])
    if scenario == 'cursor':
        cli(s, 'chat set self --title Apricot')
        later = next_event(event['cursor'])
        assert later['cursor'] != event['cursor']
        eq(later['changes']['title'], 'Apricot')
    if scenario == 'settings':
        eq(event['changes']['title'], 'Plum')


for key, expected in {
    'chat-wait': 'Return the correct chat once its reply is available',
    'account-wait': 'Immediately return an account that is already usable',
    'timeout': 'Return a structured timeout for a still exhausted account',
    'authentication': 'Notify subscribers after a signed-out account authenticates',
    'usage': 'Report the account that regained capacity after a reset',
    'worker': 'Identify the completed worker', 'blocked': 'Identify the chat waiting for an answer',
    'workflow': 'Identify the completed workflow run', 'failure': 'Identify the stage failure that blocked a workflow',
    'settings': 'Include the changed title in the event for this chat',
    'cursor': 'Resume after the first event and return only the next change',
}.items():
    command = {'chat-wait': 'chat wait', 'account-wait': 'account wait', 'timeout': 'account wait'}.get(key, 'events watch')
    live('subscriptions', 'event-' + key, command, 'Subscribe to ' + key,
         expected, lambda s, k=key: events(s, k), ACCOUNTS)


item('authority', 'Inspect effective grants. Delegate only a subset of the caller’s authority, enforce scope on the server and reserve authentication and personal decisions for the user.')


@contextmanager
def acting_as(s, chat):
    original = s.env['ATELIER_CHAT_SESSION_ID']
    s.env['ATELIER_CHAT_SESSION_ID'] = chat
    try:
        yield
    finally:
        s.env['ATELIER_CHAT_SESSION_ID'] = original


def delegate(s, capability):
    child = start(s, True)
    wait_for(s, child, 'idle')
    cli(s, f'permissions set --chat {child} --deny {capability}')
    with acting_as(s, child):
        permissions = cli(s, 'permissions show self')
        assert capability in permissions['denied']
        assert capability not in permissions['allowed']
    assert capability not in cli(s, 'permissions show self')['denied']


for capability in ('chat.manage', 'worker.manage', 'account.manage', 'settings.global', 'settings.project',
                   'plugin.install', 'file.write', 'worktree.manage', 'usage.paid', 'system.manage',
                   'task.decide', 'workflow.decide'):
    label = capability.replace('.', '-')
    live('authority', 'scope-' + label, 'permissions set', 'Restrict ' + capability + ' for one worker',
         'The effective restriction applies to that worker and leaves the parent unchanged',
         lambda s, k=capability: delegate(s, k))


def restricted(s, action):
    child = start(s, True)
    wait_for(s, child, 'idle')
    cli(s, f'permissions set --chat {child} --deny file.write,worker.manage,permissions.manage')
    with acting_as(s, child):
        if action == 'write':
            cli(s, 'file write sample.txt --text changed', fail='permission_denied')
            eq((s.project / 'sample.txt').read_text(), 'orchard\n')
        elif action == 'read':
            assert 'orchard' in json.dumps(cli(s, 'file read sample.txt'))
        elif action == 'spawn':
            cli(s, 'worker enable', fail='permission_denied')
        elif action == 'escalate':
            cli(s, 'permissions set --chat self --allow file.write', fail='permission_denied')
            assert 'file.write' in cli(s, 'permissions show self')['denied']
        elif action == 'parent':
            cli(s, f'permissions set --chat {s.chat} --deny file.read', fail='permission_denied')
        elif action == 'approval':
            cli(s, 'permissions set --chat self --allow owner.approve', fail='permission_denied')
        elif action == 'history':
            cli(s, 'permissions set --chat self --allow file.write', fail='permission_denied')
    if action == 'history':
        denied = cli(s, f'history --chat {child} --status denied')
        assert any(e['actor'] == child and e['action'] == 'permissions.set' for e in denied)


for key, outcome in {
    'write': 'Refuse a file write and keep the original file unchanged',
    'read': 'Allow reads when only writes are denied',
    'spawn': 'Refuse worker management after delegation is restricted',
    'escalate': 'Reject self-granted access and retain the effective denial',
    'parent': 'Prevent a child from changing the parent’s policy',
    'approval': 'Prevent an agent from granting itself the user’s approval authority',
    'history': 'Record the rejected privilege change under the actual requesting worker',
}.items():
    live('authority', 'authority-' + key, 'permissions set', 'Act as a restricted worker for ' + key,
         outcome, lambda s, k=key: restricted(s, k))


item('audit-history', 'Record attributable changes, previous and new values, time, affected resources, status and undo information. Support previews, validation and conflict-safe rollback.')


def audit(s, key):
    cid = start(s)
    old = show(s, cid)['title']
    cmd = f'chat set {cid} --title Cherry'
    if key == 'preview':
        preview = cli(s, cmd + ' --dry-run')
        eq(preview['changes']['title'], 'Cherry')
        eq(show(s, cid)['title'], old)
        return
    if key == 'rollback':
        cli(s, cmd + ' --model unknown-fixture-model', fail='invalid_model')
        eq(show(s, cid)['title'], old)
        return
    before = time.time()
    change = cli(s, cmd)['changeId']
    entry = row(cli(s, 'history'), id=change)
    if key == 'actor':
        eq(entry['actor'], s.chat)
    elif key == 'target':
        eq(entry['target'], cid)
    elif key == 'project':
        eq(entry['project'], s.project_id)
    elif key == 'timestamp':
        at = datetime.fromisoformat(entry['at'].replace('Z', '+00:00')).timestamp()
        assert before - 1 <= at <= time.time() + 1
    elif key == 'diff':
        eq((entry['before']['title'], entry['after']['title']), (old, 'Cherry'))
    elif key == 'status':
        eq(entry['status'], 'applied')
        eq(show(s, cid)['title'], 'Cherry')
    elif key == 'filter':
        assert any(e['id'] == change for e in cli(s, 'history --chat ' + s.chat))
        assert not any(e['id'] == change for e in cli(s, 'history --chat ' + cid))
    elif key == 'conflict':
        cli(s, f'chat set {cid} --title Lemon')
        cli(s, 'undo ' + change, fail='conflict')
        eq(show(s, cid)['title'], 'Lemon')
    else:
        eq(entry['reversible'], True)
        cli(s, 'undo ' + change)
        eq(show(s, cid)['title'], old)
        if key == 'undo-record':
            record = row(cli(s, 'history'), undoOf=change)
            eq(record['actor'], s.chat)
            eq(record['status'], 'applied')
        if key == 'repeat':
            cli(s, 'undo ' + change, fail='already_undone')
            eq(show(s, cid)['title'], old)


for key, result in {
    'actor': 'Record the calling agent', 'target': 'Record the affected conversation',
    'project': 'Record the affected project', 'timestamp': 'Use the actual mutation time',
    'diff': 'Report previous and new titles', 'status': 'Report applied only for a persisted change',
    'filter': 'Filter history by acting chat independently of the target',
    'undo': 'Restore the original title', 'undo-record': 'Attribute the reversal and link it to the original change',
    'repeat': 'Do not reverse the same change twice', 'conflict': 'Do not overwrite a newer title during undo',
    'preview': 'Preview the new title with no side effects', 'rollback': 'Reject the whole invalid patch and keep the title',
}.items():
    verb = ('undo' if key in ('undo', 'undo-record', 'repeat', 'conflict') else
            'chat set' if key in ('preview', 'rollback') else 'history')
    live('audit-history', 'audit-' + key, verb, 'Inspect a title change for ' + key,
         result, lambda s, k=key: audit(s, k))


def remediate(s, key):
    if key == 'workflow':
        config = dict(id='fruit', name='Fruit', enabled=True, trigger=dict(kind='manual'),
                      agent=dict(provider=s.provider), stages=[
                          dict(id='read', kind='command', name='Read', prompt='cat ready.txt', routes=[])])
        cli(s, 'workflow save', config)
        rid = cli(s, 'workflow start fruit')['id']
        eq(cli(s, f'workflow wait {rid} --timeout 2')['state'], 'needs_owner')
        (s.project / 'ready.txt').write_text('Harvest')
        cli(s, f'doctor --workflow {rid} --fix')
        eq(cli(s, f'workflow wait {rid} --timeout 2')['state'], 'completed')
    elif key == 'model':
        result = cli(s, f'chat create --provider {s.provider} --model missing --selection preferred')
        assert show(s, result['id'])['model'] in (s.model, 'fixture-model-two')
        assert 'missing' in result['reason']
    elif key == 'crash':
        import os
        import signal
        cid = start(s, brief=BRIEF)
        pid = wait_for(s, cid, 'idle')['pid']
        # Signal only a fixture child with this isolated test's exact environment.
        assert s.root.is_relative_to(Path(__file__).resolve().parents[2])
        assert b'WORKBENCH_E2E_RUN=' + bytes(s.root) in Path(f'/proc/{pid}/environ').read_bytes().split(b'\0')
        os.kill(pid, signal.SIGKILL)
        cli(s, f'doctor --chat {cid} --fix')
        now = wait_for(s, cid, 'idle')
        assert now['pid'] and now['pid'] != pid
        assert BRIEF in json.dumps(cli(s, f'chat messages {cid}'))
    elif key == 'stall':
        cid = start(s, True, brief='run the long command')
        wait_for(s, cid, 'running_tool')
        cli(s, f'doctor --worker {cid} --stalled-after 0 --fix')
        assert show(s, cid)['state'] != 'running_tool'
        assert 'run the long command' in json.dumps(cli(s, f'chat messages {cid}'))
    elif key == 'context':
        cid = start(s, brief=BRIEF)
        wait_for(s, cid, 'idle')
        response = cli(s, f'doctor --chat {cid} --compact-at 0 --fix')
        assert response['action'] in ('compact', 'handoff')
        assert BRIEF in json.dumps(cli(s, f'chat messages {cid}'))
    else:
        # Force each launcher to use its automatic default; the caller's own account is full.
        if key == 'worker':
            cli(s, f'worker enable --provider {s.provider}')
            reply = cli(s, ['worker', 'start', '--title', 'Fruit', '--text', BRIEF])
        else:
            reply = cli(s, ['chat', 'create', '--provider', s.provider, '--text', BRIEF])
        eq(wait_for(s, reply['id'], 'idle')['account'], s.account)
        populated(reply['reason'])


for k, label in {
    'workflow': 'Resume the same blocked run when its missing input becomes available',
    'model': 'Use and explain a supported replacement for a preferred model',
    'crash': 'Restore the conversation after its provider process crashes',
    'stall': 'Recover an unresponsive worker and retain its original brief',
    'context': 'Compact or hand off a conversation at its context threshold',
    'worker': 'Start an agent-created worker with the usable account by default',
    'chat': 'Start an agent-created conversation with the usable account by default',
}.items():
    live('recovery', 'automatic-' + k, {'worker': 'worker start', 'chat': 'chat create', 'model': 'chat create'}.get(k, 'doctor'),
         'Exercise automatic recovery for ' + k, label, lambda s, key=k: remediate(s, key), ACCOUNTS)
