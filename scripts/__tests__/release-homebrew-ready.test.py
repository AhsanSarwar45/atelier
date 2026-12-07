#!/usr/bin/env python3
"""Check release advertisement ordering without publishing a release."""
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def check():
    workflow = (ROOT / '.github/workflows/release.yml').read_text()
    creation = workflow.split('- name: Create Release', 1)[1].split('\n      - name:', 1)[0]
    assert re.search(r'make_latest:\s*[\'\"]?false[\'\"]?\s*$', creation, re.M), 'CI advertises the release before Homebrew publication'
    script = (ROOT / 'scripts/release.sh').read_text()
    finalization = script[script.index('TAPLOG=$(mktemp)'):]
    for mode in ('success', 'tap-failure', 'promotion-failure'):
        with tempfile.TemporaryDirectory(prefix='release-ready-') as temporary:
            root = Path(temporary)
            (root / 'scripts').mkdir()
            (root / 'bin').mkdir()
            (root / 'scripts/tap.sh').write_text('''#!/bin/sh
if [ "$MODE" = tap-failure ]; then exit 1; fi
printf 0.1.1 > "$STATE/tap-version"
''')
            gh = root / 'bin/gh'
            gh.write_text('''#!/bin/sh
if [ "$1 $2" != 'release edit' ]; then exit 2; fi
if [ "$MODE" = promotion-failure ]; then exit 1; fi
[ "$(cat "$STATE/tap-version")" = 0.1.1 ] || exit 3
case " $* " in *' --latest'*) ;; *) exit 4 ;; esac
printf '%s' "$3" > "$STATE/latest"
''')
            gh.chmod(0o755)
            (root / 'latest').write_text('v0.1.0')
            env = dict(os.environ, MODE=mode, STATE=str(root), PATH=str(root / 'bin') + ':' + os.environ['PATH'])
            prefix = 'set -uo pipefail\nNEXT=0.1.1\nSOURCE=example/atelier\ndie() { echo "$*" >&2; exit 1; }\nok() { :; }\nstep() { :; }\n'
            result = subprocess.run(['bash'], input=prefix + finalization, cwd=root, env=env, text=True, capture_output=True, timeout=10)
            if mode == 'success':
                assert result.returncode == 0, result.stderr
                assert (root / 'latest').read_text() == 'v0.1.1', 'successful tap publication did not promote the release'
            else:
                assert result.returncode != 0, mode + ' reported success'
                assert (root / 'latest').read_text() == 'v0.1.0', mode + ' advertised an incomplete release'


if __name__ == '__main__':
    try:
        check()
    except (AssertionError, subprocess.SubprocessError) as error:
        print('FAIL release-homebrew-ready:', error)
        raise SystemExit(1)
    print('PASS release-homebrew-ready')
