#!/usr/bin/env python3
"""Check the last successful Release runs on GitHub.

    release-speed.test.py time      the last run finished within LIMIT_SECONDS
    release-speed.test.py repeat    each of the last three runs did
    release-speed.test.py cache     the last run moved at most CACHE_LIMIT_MB of caches
    release-speed.test.py archive   its archive holds a working server and the adapters

A run started with publishing turned off counts: it does the same work.
"""
import datetime
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import zipfile

LIMIT_SECONDS = 420
CACHE_LIMIT_MB = 800
REPO = 'AhsanSarwar45/atelier'


def gh(*args):
    return subprocess.run(['gh', *args], check=True, text=True, capture_output=True, timeout=100).stdout


def last_runs(count):
    runs = json.loads(gh('run', 'list', '-R', REPO, '--workflow', 'release.yml', '--status', 'success',
                         '--limit', str(count), '--json', 'databaseId,startedAt,updatedAt,headBranch'))
    assert len(runs) == count, f'found {len(runs)} successful runs, need {count}'
    return runs


def seconds(run):
    start, end = (datetime.datetime.fromisoformat(run[key].replace('Z', '+00:00')) for key in ('startedAt', 'updatedAt'))
    return int((end - start).total_seconds())


def check_time(count):
    taken = [seconds(run) for run in last_runs(count)]
    print('release_seconds=' + ','.join(map(str, taken)))
    assert max(taken) <= LIMIT_SECONDS, f'{max(taken)} s is over {LIMIT_SECONDS} s'


def check_cache():
    run = last_runs(1)[0]['databaseId']
    artifacts = json.loads(gh('api', f'repos/{REPO}/actions/runs/{run}/artifacts'))['artifacts']
    kept = sum(a['size_in_bytes'] for a in artifacts if 'cache' in a['name'])
    caches = json.loads(gh('api', f'repos/{REPO}/actions/caches?key=release-&ref=refs/heads/main&per_page=100'))['actions_caches']
    newest = {}
    for cache in sorted(caches, key=lambda c: c['created_at']):
        newest[cache['key'].rsplit('-', 1)[0]] = cache['size_in_bytes']
    megabytes = (kept + sum(newest.values())) // 1_000_000
    print(f'cache_mb={megabytes}')
    assert megabytes <= CACHE_LIMIT_MB, f'{megabytes} MB is over {CACHE_LIMIT_MB} MB'
    assert newest, 'main holds no release- cache for a tag to restore'


class KeepAddress(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def download(run, name, target):
    """Fetch an artifact in parallel ranges: one connection takes minutes."""
    listed = json.loads(gh('api', f'repos/{REPO}/actions/runs/{run}/artifacts?name={name}'))['artifacts']
    assert listed, f'run {run} has no {name}'
    request = urllib.request.Request(listed[0]['archive_download_url'],
                                     headers={'Authorization': 'Bearer ' + gh('auth', 'token').strip()})
    try:
        urllib.request.build_opener(KeepAddress).open(request, timeout=30)
        raise AssertionError('GitHub gave no download address')
    except urllib.error.HTTPError as answer:
        assert answer.code == 302, f'GitHub answered {answer.code}'
        address = answer.headers['Location']
    size, part = listed[0]['size_in_bytes'], 8_000_000

    def fetch(start):
        end = min(start + part, size) - 1
        for attempt in range(3):
            try:
                piece = urllib.request.Request(address, headers={'Range': f'bytes={start}-{end}'})
                with urllib.request.urlopen(piece, timeout=60) as answer:
                    data = answer.read()
                assert len(data) == end - start + 1, 'a part is incomplete'
                return data
            except OSError:
                if attempt == 2:
                    raise

    with ThreadPoolExecutor(16) as pool, open(target, 'wb') as out:
        for data in pool.map(fetch, range(0, size, part)):
            out.write(data)


def check_archive():
    run = last_runs(1)[0]['databaseId']
    with tempfile.TemporaryDirectory(prefix='release-archive-') as folder:
        download(run, 'atelier-linux-x64', f'{folder}/artifact.zip')
        with zipfile.ZipFile(f'{folder}/artifact.zip') as packed:
            packed.extractall(folder)
        subprocess.run(['tar', '-xzf', f'{folder}/atelier-linux-x64.tar.gz', '-C', folder], check=True)
        root = Path(folder)
        assert (root / 'atelier-adapters/manifest.json').is_file(), 'the adapters are missing'
        assert (root / 'atelier-speech-linux-x86_64').is_file(), 'the speech program is missing'
        assert b'atelier.apk' in (root / 'atelier').read_bytes(), 'the Android app is not embedded'
        home = root / 'home'
        home.mkdir()
        env = {'HOME': str(home), 'PATH': os.environ['PATH'], 'ATELIER_DATA_DIR': str(home / 'data')}
        said = subprocess.run([str(root / 'atelier'), '--version'], env=env, text=True, capture_output=True, timeout=30)
        assert said.returncode == 0 and any(c.isdigit() for c in said.stdout), f'--version failed: {said.stdout}{said.stderr}'
        print(said.stdout.strip())


MODES = {'time': lambda: check_time(1), 'repeat': lambda: check_time(3), 'cache': check_cache, 'archive': check_archive}

if __name__ == '__main__':
    mode = sys.argv[1]
    try:
        MODES[mode]()
    except (AssertionError, OSError, subprocess.SubprocessError) as error:
        print(f'FAIL release-{mode}: {error}')
        raise SystemExit(1)
    print(f'PASS release-{mode}')
