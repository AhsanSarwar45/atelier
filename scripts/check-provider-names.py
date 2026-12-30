#!/usr/bin/env python3
"""Only a provider's own adapter names the provider.

Everything Atelier knows about a provider is in one folder,
`server/src/provider_cli/<id>/`. The rest of the app and its scripts ask the
adapter. This script fails, with a list, when shared code

  names a provider     a word of any adapter's `terms.txt`, in code, text or a
                       comment, also inside a longer name (`readCodexStatus`)
  compares with one    a provider's id in quotes in a comparison, a `match` arm
                       or a `case`, whatever the variable is called
  tells them apart     any quoted text compared with a value named `provider`
  counts them          an index, a slice or a length of the list of providers
  answers for them     a default body for a capability, which would let an
                       adapter leave a question unanswered

and when an adapter's folder has no `mod.rs`, `terms.txt` or `icon.svg`.

A provider also has two names: `name` is the family of its models, `cli_name`
the program the user installs. In its own folder this script fails when a
quoted text has a program's name without its " CLI": the text has to say
either the family or the whole name of the program.

Tests may name providers. So may prose for people: README, docs, changelog.
A word that means something else in one file is listed, with the reason, in
`scripts/provider-names-allowed.tsv`; an entry nothing needs any more fails.

    check-provider-names.py [--root DIR] [--summary]
"""
import argparse
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

ADAPTERS = 'server/src/provider_cli'
ALLOWED = 'scripts/provider-names-allowed.tsv'
READ = re.compile(r'^(server/(src|assets)/|server/[^/]+$|src/|public/|scripts/|machinery/|packaging/|\.github/|[^/]+\.(js|ts|json|mjs|sh|nix)$)')
SKIPPED = re.compile(
    r'(^|/)(__tests__|tests)/|\.test\.(ts|tsx|mjs|js|sh)$|_tests?\.(rs|py)$|(^|/)tests\.rs$|(^|/)(README|CHANGELOG)[^/]*$'
    r'|\.lock$|-lock\.(json|yaml)$|\.(svg|png|ico|woff2?|gz)$'
    # One-time migrations of files and rows older releases wrote.
    r'|^server/src/(join|personal|rules|older_releases)\.rs$|^server/src/workbench/store/legacy_names\.rs$'
    # A published list of other people's MCP servers.
    r'|^server/assets/mcp-catalogue\.json$'
    # The makers of models, which are not providers.
    r'|^server/src/provider_cli/publishers/')
LIST = f'{ADAPTERS}/adapters.rs'
TEXT = r'''(?:Some\()?&?["'`]'''


def files(root):
    listed = subprocess.run(['git', '-C', root, 'ls-files', '-co', '--exclude-standard'], capture_output=True, text=True)
    names = listed.stdout.splitlines() if listed.returncode == 0 else [str(path.relative_to(root)) for path in root.rglob('*') if path.is_file()]
    return sorted(set(names))


def adapters(root):
    """The words of each adapter: (id, words anywhere, words only in quotes)."""
    found = {}
    for folder in sorted((root / ADAPTERS).iterdir()):
        if not folder.is_dir() or folder.name == 'publishers':
            continue
        try:
            lines = [line.strip() for line in (folder / 'terms.txt').read_text().splitlines()]
        except OSError:
            lines = []
        words = [line for line in lines if line and not line.startswith('#')]
        found[folder.name] = ([word for word in words if word[0] != '"'], [word.strip('"') for word in words if word[0] == '"'])
    return found


def term(word):
    """A word also counts inside a longer name. A short one only as a part of
    the name, so that `opus` is not found in `octopus`."""
    loose = re.sub(r'[ _-]', '[ _-]?', re.escape(word.lower()).replace('\\ ', ' ').replace('\\-', '-'))
    return loose if len(word) > 5 else rf'(?<![a-z]){loose}(?![a-z])'


def split_names(line):
    """`readGptUsage` as `read_Gpt_Usage`, so that the parts of a name are seen."""
    return re.sub(r'(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])', '_', line)


def programs(root, known):
    """For each adapter whose program is called "Acme CLI": what finds "Acme"
    alone. A path, a longer name and "Acme CLI" itself are left alone."""
    found = {}
    for name in known:
        try:
            called = re.search(r'\bcli_name: "([^"]+) CLI"', (root / ADAPTERS / name / 'mod.rs').read_text())
        except OSError:
            continue
        if called:
            found[name] = re.compile(rf'(?<![\w./-]){re.escape(called[1])}(?! CLI\b)(?![\w/-])')
    return found


def quoted(line):
    """What is in double quotes on a line, without its comment."""
    code = re.match(r'(?:[^"/]|"(?:[^"\\]|\\.)*"|/(?!/))*', line)[0]
    return re.findall(r'"((?:[^"\\]|\\.)*)"', code)


def without_tests(name, lines):
    """The lines of a file with its Rust test modules left out, numbered."""
    until = None
    for number, line in enumerate(lines, 1):
        if until is not None:
            if line == until:
                until = None
            continue
        if name.endswith('.rs') and re.match(r'\s*#\[cfg\((all\()?test\b', line):
            following = next((text for text in lines[number:number + 4] if not text.lstrip().startswith('#[')), '')
            if following.rstrip().endswith('{'):
                until = following[:len(following) - len(following.lstrip())] + '}'
                continue
        yield number, line


def main():
    options = argparse.ArgumentParser()
    options.add_argument('--root', type=Path, default=Path(__file__).resolve().parent.parent)
    options.add_argument('--summary', action='store_true', help='counts for each file, not each line')
    options = options.parse_args()
    root = options.root.resolve()
    known = adapters(root)
    problems = []
    for name in known:
        for needed in ('mod.rs', 'terms.txt', 'icon.svg'):
            if not (root / ADAPTERS / name / needed).is_file():
                problems.append((f'{ADAPTERS}/{name}', 0, f'has no {needed}'))

    words = {word: re.compile(term(word)) for plain, _ in known.values() for word in plain}
    any_word = re.compile('|'.join(pattern.pattern for pattern in words.values()) or r'(?!)')
    ids = '|'.join(re.escape(name) for name in sorted(set(known) | {word for _, quoted in known.values() for word in quoted}))
    id_text = rf'''["'`](?:{ids})["'`]'''
    provider = r'''\b\w*provider(?:_id|Id)?(?:\(\))?(?:\.as_str\(\)|\.as_deref\(\))?'''
    rules = [
        ('compares with a provider\'s id', re.compile(rf'[=!]==?\s*(?:Some\()?&?{id_text}|{id_text}\)?\s*(?:[=!]==?|=>|\|)|\bcase {id_text}|(?:includes|contains|eq|matches!)\([^)]*{id_text}')),
        ('gives a provider\'s id', re.compile(rf'''provider\w*["']?\s*[:=(,]\s*(?:Some\()?{id_text}''', re.I)),
        ('compares a provider with text', re.compile(rf'{provider}\s*[=!]==?\s*{TEXT}|{TEXT}[\w-]+["\'`]\)?\s*[=!]==?\s*[\w.]*{provider}(?!\w)', re.I)),
        ('counts or indexes providers', re.compile(r'\b(?:\w*providers|ADAPTERS|adapters::all\(\)|provider_cli::all\(\))\s*(?:\[\d|\.slice\(|\.at\(|\.nth\(|\.first\(|\.last\(|\.length\b|\.len\(\))', re.I)),
    ]
    defaults = re.compile(r'^\s+fn \w+\(&self[^)]*\)\s*->\s*(?:Support<|Option<&\'static dyn)[^;{]*\{')

    allowed, used = {}, set()
    if (root / ALLOWED).is_file():
        for line in (root / ALLOWED).read_text().splitlines():
            if line and not line.startswith('#'):
                file, word, _why = line.split('\t')
                allowed[(file, word.lower())] = line

    half = programs(root, known)
    for name in files(root):
        parts = name.split('/')
        if name.startswith(f'{ADAPTERS}/') and len(parts) > 4 and parts[3] in half and name.endswith(('.rs', '.json')) and not SKIPPED.search(name):
            for number, line in without_tests(name, (root / name).read_text().split('\n')):
                if any(half[parts[3]].search(text) for text in quoted(line)):
                    problems.append((name, number, 'names a program without its "CLI"'))
        own = name.startswith(f'{ADAPTERS}/') and len(parts) > 4 and parts[3] in known
        own = own or (name.startswith('scripts/providers/') and len(parts) > 3 and parts[2] in known)
        if own or not READ.match(name) or SKIPPED.search(name) or name in (ALLOWED, 'scripts/check-provider-names.py'):
            continue
        try:
            lines = (root / name).read_text().split('\n')
        except (OSError, UnicodeDecodeError):
            continue
        # A file of an adapter that is not in its folder is still shared code.
        if any_word.search(split_names(name).lower()):
            problems.append((name, 0, 'has a provider\'s name'))
        for number, line in without_tests(name, lines):
            if name == LIST and re.fullmatch(r'\s*(pub(\(crate\))? )?mod \w+;|\s*&\w+::\w+,?', line):
                continue
            split = split_names(line).lower()
            named = [word for word, pattern in words.items() if pattern.search(split)] if any_word.search(split) else []
            used |= {(name, word.lower()) for word in named} & set(allowed)
            named = [word for word in named if (name, word.lower()) not in allowed]
            if named:
                problems.append((name, number, f'names a provider: {named[0]}'))
                continue
            if name.startswith(f'{ADAPTERS}/') and defaults.search(line):
                problems.append((name, number, 'answers for every adapter'))
            for why, pattern in rules:
                if pattern.search(line):
                    problems.append((name, number, why))
                    break
    for entry in sorted(set(allowed) - used):
        problems.append((ALLOWED, 0, f'nothing needs this entry: {allowed[entry]}'))

    if not problems:
        print(f'No provider is named outside its adapter ({len(known)} adapters).')
        return 0
    if options.summary:
        for name, count in Counter(name for name, _, _ in problems).most_common():
            print(f'{count:5} {name}')
    else:
        for name, number, why in problems:
            print(f'{name}:{number}: {why}' if number else f'{name}: {why}')
    print(f'PROVIDER NAMED OUTSIDE ITS ADAPTER: {len(problems)} places in {len({name for name, _, _ in problems})} files')
    return 1


if __name__ == '__main__':
    sys.exit(main())
