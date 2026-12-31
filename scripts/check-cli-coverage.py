#!/usr/bin/env python3
"""Compare the UI capabilities with the installed program and its help registry."""
import json
from pathlib import Path
import subprocess
import sys


def load():
    if '--stdin' in sys.argv:
        return json.load(sys.stdin)
    root = Path(__file__).resolve().parents[1]
    cli = root / 'result/bin/atelier'
    if not cli.exists():
        cli = root / 'server/target/debug/atelier'

    def listing(*args):
        return json.loads(subprocess.check_output([cli, *args, '--json']))

    return dict(ui=json.loads((root / 'src/workbench/capabilities.generated.json').read_text()),
                commands=listing('commands'), controls=listing('app', 'controls'))


def audit(ui, commands, controls):
    errors = []
    paths = {c['path'] for c in commands if c['audience'] == 'agent'}
    for c in commands:
        if c['path'] in paths:
            for key in ('guide', 'json', 'outputs', 'permissions', 'example', 'exitCodes', 'recovery'):
                if not c.get(key):
                    errors.append(f"{c['path']} lacks {key}")
    reference = {c['id']: c for c in ui}
    actual = {c['id']: c for c in controls}
    if len(reference) != len(ui) or len(actual) != len(controls):
        errors.append('Duplicate control IDs')
    for key in reference.keys() | actual.keys():
        if reference.get(key) != actual.get(key):
            errors.append(f'{key} differs between the UI and the CLI')
    for key, control in actual.items():
        if not control.get('read'):
            errors.append(f'{key} lacks a read command')
        for a in control['actions']:
            if a['actor'] != 'agent':
                if not a.get('reason') or not a.get('resume'):
                    errors.append(f'{key} lacks a reason or resume command')
                continue
            if not a.get('verify') or not a.get('outputs'):
                errors.append(f'{key} lacks verification or output information')
            command = a.get('command', '').removeprefix('atelier ')
            if not any(command == p or command.startswith(p + ' ') for p in paths):
                errors.append(f'{key} references missing command {command}')
    for path in paths:
        if 'command.' + path.replace(' ', '.') not in actual:
            errors.append(f'{path} lacks a UI mapping')
    return errors


if __name__ == '__main__':
    issues = audit(**load())
    if issues:
        sys.exit('\n'.join(sorted(issues)))
