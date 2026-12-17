#!/usr/bin/env python3
"""Exercise release isolation with real Git repositories and fake remote services."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

SOURCE = Path(__file__).resolve().parents[2]
REAL_GIT = shutil.which('git')


def check(mode):
    with tempfile.TemporaryDirectory(prefix='release-committed-') as temporary:
        root = Path(temporary)
        repo = root / 'repo'
        repo.mkdir()
        bin_dir = root / 'bin'
        bin_dir.mkdir()
        env = dict(os.environ, GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null',
                   GIT_AUTHOR_NAME='Release test', GIT_AUTHOR_EMAIL='test@example.invalid',
                   GIT_COMMITTER_NAME='Release test', GIT_COMMITTER_EMAIL='test@example.invalid')
        for key in list(env):
            if key.startswith('GIT_CONFIG_KEY_') or key.startswith('GIT_CONFIG_VALUE_') or key == 'GIT_CONFIG_COUNT':
                env.pop(key)

        def git(*args):
            return subprocess.check_output([REAL_GIT, *args], cwd=repo, env=env).decode().strip()

        def write(name, content):
            path = repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)

        git('init', '-q', '-b', 'main')
        for name in ('release.sh', 'release-bump.sh'):
            write('scripts/' + name, (SOURCE / 'scripts' / name).read_text())
        write('scripts/tap.sh', '#!/bin/sh\nexit 0\n')
        write('package.json', json.dumps({'name': 'release-test', 'version': '0.1.0'}, indent=2) + '\n')
        write('package-lock.json', json.dumps({'name': 'release-test', 'version': '0.1.0',
              'lockfileVersion': 3, 'packages': {'': {'name': 'release-test', 'version': '0.1.0'}}}, indent=2) + '\n')
        write('server/Cargo.toml', '[package]\nname = "atelier"\nversion = "0.1.0"\n')
        write('server/Cargo.lock', 'version = 3\n[[package]]\nname = "atelier"\nversion = "0.1.0"\n')
        write('flake.nix', '{ version = "0.1.0"; }\n')
        write('content.txt', 'initial\n')
        git('add', '.')
        git('-c', 'commit.gpgsign=false', 'commit', '-qm', 'initial')
        git('tag', 'v0.1.0')
        write('content.txt', 'committed\n')
        git('add', '.')
        git('-c', 'commit.gpgsign=false', 'commit', '-qm', 'fix: committed change')
        base = git('rev-parse', 'HEAD')
        remote = root / 'remote.git'
        git('init', '--bare', '-q', str(remote))
        git('remote', 'add', 'origin', str(remote))
        git('push', '-q', 'origin', 'main', '--tags')
        if mode != 'clean':
            # Uncommitted edits, including to a version file, must not be published or touched.
            write('content.txt', 'staged\n')
            write('package.json', json.dumps({'name': 'local-edits', 'version': '9.9.9'}) + '\n')
            git('add', 'content.txt', 'package.json')
            write('content.txt', 'unstaged\n')
            write('untracked.txt', 'untracked\n')
            # An edited helper must not control the version of the committed release.
            write('scripts/release-bump.sh', '#!/bin/sh\necho major\n')
        before = {str(p.relative_to(repo)): p.read_bytes() for p in repo.rglob('*')
                  if p.is_file() and '.git' not in p.relative_to(repo).parts}
        index = (repo / '.git/index').read_bytes()
        status = git('status', '--porcelain=v1', '--untracked-files=all')
        key = root / 'key'
        key.touch()
        mocks = {
            'git': '#!/bin/bash\nif [[ "$1 $2 $3" == "remote get-url --push" ]]; then\n echo git@github.com:AhsanSarwar45/atelier.git\nelse\n exec ' + REAL_GIT + ' "$@"\nfi\n',
            'ssh-add': '#!/bin/sh\nexit 0\n',
            'ssh': '#!/bin/sh\necho "Hi AhsanSarwar45! You have successfully authenticated"\n',
            'gh': '#!/bin/sh\nif [ \"$1 $2\" = \"run watch\" ] && [ \"$RELEASE_TEST_MODE\" = failure ]; then exit 1; fi\ncase "$1 $2" in\n "api user") echo AhsanSarwar45 ;;\n "run list") echo 123 ;;\nesac\n',
        }
        for name, content in mocks.items():
            path = bin_dir / name
            path.write_text(content)
            path.chmod(0o755)
        def worktree_paths():
            return [l for l in git('worktree', 'list', '--porcelain').splitlines() if l.startswith('worktree ')]
        worktrees = worktree_paths()
        temp_dir = root / 'temporary'
        temp_dir.mkdir()
        release_env = dict(env, TMPDIR=str(temp_dir), RELEASE_TEST_MODE=mode, PATH=str(bin_dir) + ':' + env['PATH'],
                           RELEASE_SSH_KEY=str(key), SSH_AUTH_SOCK=str(root / 'fake.sock'))
        args = ['bash', 'scripts/release.sh'] + (['--dry-run'] if mode == 'dry-run' else [])
        run = subprocess.run(args, cwd=repo, env=release_env,
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        if mode == 'clean':
            assert 'local main has the release commit' in run.stdout, run.stdout
        if mode == 'failure':
            assert run.returncode != 0 and 'Linux package publication failed' in run.stdout, run.stdout
        else:
            assert run.returncode == 0, 'release rejected uncommitted changes:\n' + run.stdout
        assert not list(temp_dir.glob('atelier-release.*')), 'temporary release checkout was not removed: ' + str(list(temp_dir.glob('atelier-release.*')))
        assert worktree_paths() == worktrees, 'temporary worktree registration remains'
        published = git('--git-dir=' + str(remote), 'rev-parse', 'main')
        if mode == 'dry-run':
            assert published == base, 'dry run published a commit'
            assert git('tag', '-l') == 'v0.1.0', 'dry run created a tag'
        else:
            assert git('--git-dir=' + str(remote), 'rev-parse', 'v0.1.1^{commit}') == published
            assert git('rev-parse', published + '^') == base, 'release parent differs from starting HEAD'
            assert git('show', published + ':content.txt') == 'committed', 'local source edits published'
            assert json.loads(git('show', published + ':package.json')) == {'name': 'release-test', 'version': '0.1.1'}, 'local manifest edits published'
            assert 'untracked.txt' not in git('ls-tree', '-r', '--name-only', published).splitlines()
        if mode == 'clean':
            # Local main gets the release commit, so the next release is not behind what is online.
            assert git('rev-parse', 'HEAD') == published, 'local main does not have the release commit'
            assert git('status', '--porcelain=v1', '--untracked-files=all') == '', 'the source checkout was left dirty'
            assert json.loads((repo / 'package.json').read_text())['version'] == '0.1.1'
            return
        assert git('rev-parse', 'HEAD') == base, 'source HEAD changed'
        assert (repo / '.git/index').read_bytes() == index, 'source index changed'
        assert git('status', '--porcelain=v1', '--untracked-files=all') == status, 'source status changed'
        after = {str(p.relative_to(repo)): p.read_bytes() for p in repo.rglob('*')
                 if p.is_file() and '.git' not in p.relative_to(repo).parts}
        assert before == after, 'source working files changed'


if __name__ == '__main__':
    try:
        for mode in ('success', 'dry-run', 'failure', 'clean'):
            check(mode)
    except (AssertionError, subprocess.SubprocessError) as error:
        print('FAIL release-committed:', error)
        raise SystemExit(1)
    print('PASS release-committed: committed snapshot published; local files and index preserved')
