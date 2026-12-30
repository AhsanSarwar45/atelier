#!/usr/bin/env python3
"""Give a throwaway server its own account folder for every provider.

A server started by a test must never read or write the folders the user's own
programs use. Each provider says where it keeps an account in
`scripts/providers/<id>/home.json`:

    variable   the environment variable that moves the folder
    folder     where it is otherwise, in the home folder
    program    the environment variable that names the provider's program, if it
               has one
    make       folders the program expects to find in it
    login      files that hold the login, copied only for a live run
    signedOut  a file that keeps the program from using a login the computer
               keeps outside the folder; left out for a live run

    homes.py env RUN       make RUN/<id> and print `export NAME=…` for a shell
    homes.py json RUN      the same, printed as one JSON object
                           (either with --fresh empties the folders first)
    homes.py no-programs RUN  print `export NAME=…` that hides every provider's
                              program on this computer; a test then names its own
    homes.py sign-in RUN   copy the logins, for a run against the real services
    homes.py sign-out RUN  remove the copies

`env` also exports BEADS_E2E_REAL_HOMES, the user's own folder for each provider
as JSON, so that a test can refuse to write there. `sign-in` reads it, because
by then the variables name the folders of the run. A provider the user is not
signed in to is reported and left out.
"""
import json
import os
import shlex
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REAL = 'BEADS_E2E_REAL_HOMES'
FAR_AHEAD = 10 * 365 * 24 * 3600


def providers():
    return {file.parent.name: json.loads(file.read_text()) for file in sorted(HERE.glob('*/home.json'))}


def real_homes():
    """The user's own folders, wherever they have been moved to."""
    known = json.loads(os.environ.get(REAL) or '{}')
    return {name: known.get(name) or os.environ.get(home['variable']) or str(Path.home() / home['folder'])
            for name, home in providers().items()}


def signed_out(folder, home):
    if 'signedOut' in home:
        file = folder / home['signedOut']
        file.parent.mkdir(parents=True, exist_ok=True)
        file.touch()
        # Dated far ahead, because an old one is taken for a stale one.
        ahead = time.time() + FAR_AHEAD
        os.utime(file, (ahead, ahead))


def make(run, fresh):
    real, variables = real_homes(), {}
    for name, home in providers().items():
        folder = run / name
        if folder.resolve() == Path(real[name]).resolve():
            sys.exit(f'{folder} is the folder the user\'s own program uses')
        if fresh:
            shutil.rmtree(folder, ignore_errors=True)
        for inside in ('', *home['make']):
            (folder / inside).mkdir(parents=True, exist_ok=True)
        signed_out(folder, home)
        variables[home['variable']] = str(folder)
    variables[REAL] = json.dumps(real)
    return variables


def no_programs(run):
    # Atelier looks at no other place once a file is named.
    return {home['program']: str(run / 'not-installed') for home in providers().values() if 'program' in home}


def export(variables):
    for name, value in variables.items():
        print(f'export {name}={shlex.quote(value)}')


def sign_in(run):
    real = real_homes()
    for name, home in providers().items():
        logins = [Path(real[name]) / file for file in home['login']]
        missing = [str(file) for file in logins if not file.is_file()]
        if missing:
            print(f'{name} is not signed in: no {missing[0]}', file=sys.stderr)
            continue
        for file in logins:
            copy = run / name / file.name
            with open(os.open(copy, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'wb') as out:
                out.write(file.read_bytes())
            copy.chmod(0o600)
        if 'signedOut' in home:
            (run / name / home['signedOut']).unlink(missing_ok=True)


def sign_out(run):
    for name, home in providers().items():
        for file in home['login']:
            (run / name / file).unlink(missing_ok=True)
        if (run / name).is_dir():
            signed_out(run / name, home)


def main():
    fresh = '--fresh' in sys.argv
    what, *rest = [word for word in sys.argv[1:] if word != '--fresh'] or ['']
    if what not in ('env', 'json', 'no-programs', 'sign-in', 'sign-out') or len(rest) != 1:
        sys.exit(__doc__)
    run = Path(rest[0]).absolute()
    if what == 'env':
        export(make(run, fresh))
    elif what == 'no-programs':
        export(no_programs(run))
    elif what == 'json':
        print(json.dumps(make(run, fresh)))
    elif what == 'sign-in':
        sign_in(run)
    else:
        sign_out(run)


if __name__ == '__main__':
    main()
