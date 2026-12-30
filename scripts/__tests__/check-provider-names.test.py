#!/usr/bin/env python3
"""The provider name guard finds each way of naming a provider in shared code,
and leaves alone what is not one. Each case is one file in a small copy."""
import subprocess
import sys
import tempfile
from pathlib import Path

GUARD = Path(__file__).resolve().parent.parent / 'check-provider-names.py'
ADAPTERS = 'server/src/provider_cli'
CLEAN = {
    f'{ADAPTERS}/adapters.rs': 'mod acme;\nmod local;\n\npub static ADAPTERS: &[&dyn CliAdapter] = &[\n    &acme::ADAPTER,\n    &local::ADAPTER,\n];\n',
    f'{ADAPTERS}/acme/mod.rs': 'const ID: &str = "acme"; // Acme\nabout(About { name: "Zed", cli_name: "Acme CLI" });\n',
    f'{ADAPTERS}/acme/about.rs': '// Acme starts slowly.\nconst CLI: &str = "Acme CLI";\nfn no() -> &str { "Acme CLI is not installed. Read /opt/Acme/log." }\n\n#[cfg(test)]\nmod tests {\n    const SAID: &str = "Welcome to Acme";\n}\n',
    f'{ADAPTERS}/acme/terms.txt': '# Acme\nacme\nzed\nrocket skates\n',
    f'{ADAPTERS}/acme/icon.svg': '<svg/>',
    f'{ADAPTERS}/local/mod.rs': 'const ID: &str = "local";\n',
    f'{ADAPTERS}/local/terms.txt': '"local"\nLocal models\n',
    f'{ADAPTERS}/local/icon.svg': '<svg/>',
    'scripts/providers/acme/build.mjs': 'build("acme")\n',
    'src/ordinary.ts': 'const where = "local"; // amazed by a local folder\nif (place === "remote") go(providers.map(draw));\n',
    'server/src/tested.rs': 'fn shared() {}\n\n#[cfg(test)]\nmod tests {\n    const WHO: &str = "acme";\n}\n',
    'src/__tests__/a.test.ts': 'expect("acme")\n',
    'README.md': 'Works with Acme.\n',
}
# (what it is, file, text)
VIOLATIONS = [
    ('a comparison', 'server/src/a.rs', 'if provider == "acme" {}\n'),
    ('a match arm', 'server/src/a.rs', 'match who.as_str() {\n    "local" => 1,\n    _ => 2,\n}\n'),
    ('a comparison under another name', 'src/a.ts', "const who = String(chat.provider);\nif (who === 'local') go();\n"),
    ('a comparison the other way round', 'src/a.ts', "if ('local' === who) go();\n"),
    ('a case', 'src/a.ts', "switch (who) { case 'local': go(); }\n"),
    ('a provider nobody has yet', 'src/a.ts', "if (row.provider === 'someday') go();\n"),
    ('a list', 'src/a.ts', "const all = ['acme', 'other'];\n"),
    ('a default', 'src/a.ts', "const chosen = { provider: 'local' };\n"),
    ('a function for one provider', 'server/src/a.rs', 'fn readAcmeStatus() {}\n'),
    ('a constant for one provider', 'server/src/a.rs', 'const ACME_HOME: &str = "x";\n'),
    ('a short word in a name', 'server/src/a.rs', 'let zed_home = 1;\n'),
    ('its words', 'server/src/a.rs', 'line.contains("Rocket skates are ready")\n'),
    ('its label', 'src/a.ts', "if (descriptor.name === 'Local models') go();\n"),
    ('a comment', 'src/a.ts', '// Acme does this\n'),
    ('a style', 'src/a.css', '.acme { color: red }\n'),
    ('a script', 'scripts/a.mjs', "run('acme')\n"),
    ('a file name', 'src/acme-panel.tsx', 'export {}\n'),
    ('the first provider', 'src/a.ts', 'const first = providers[0];\n'),
    ('the first two providers', 'src/a.ts', 'draw(providers.slice(0, 2));\n'),
    ('the number of providers', 'server/src/a.rs', 'if provider_cli::all().len() > 2 {}\n'),
    ('an answer for every adapter', f'{ADAPTERS}/mod.rs', "trait CliAdapter {\n    fn usage(&self) -> Support<dyn Usage> {\n        Support::No(\"\")\n    }\n}\n"),
    ('code in the list of adapters', f'{ADAPTERS}/adapters.rs', 'mod acme;\nmod local;\nfn special() { acme::special() }\n'),
    ('code after a test module', 'server/src/a.rs', '#[cfg(test)]\nmod tests {\n}\n\nfn go() { acme() }\n'),
    ('an app by half its name', f'{ADAPTERS}/acme/usage.rs', 'Err("Acme did not answer".into())\n'),
    ('an app by half its name in its settings', f'{ADAPTERS}/acme/settings.json', '{ "description": "How Acme reads the web" }\n'),
    ('an adapter without its words', f'{ADAPTERS}/third/mod.rs', '\n'),
    ('an unused exception', 'scripts/provider-names-allowed.tsv', 'src/gone.ts\tacme\tno longer there\n'),
]


def run(changed):
    with tempfile.TemporaryDirectory() as folder:
        for name, text in {**CLEAN, **changed}.items():
            path = Path(folder, name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        return subprocess.run([sys.executable, GUARD, '--root', folder], capture_output=True, text=True)


def main():
    failed = []
    clean = run({})
    if clean.returncode:
        failed.append(f'the clean copy was refused:\n{clean.stdout}{clean.stderr}')
    allowed = run({'src/a.ts': 'const codec = "zed";\n', 'scripts/provider-names-allowed.tsv': 'src/a.ts\tzed\tan audio format\n'})
    if allowed.returncode:
        failed.append(f'an exception did not count:\n{allowed.stdout}')
    for what, name, text in VIOLATIONS:
        ran = run({name: text})
        if ran.returncode != 1 or 'PROVIDER NAMED' not in ran.stdout:
            failed.append(f'missed: {what} ({text!r})\n{ran.stdout}{ran.stderr}')
    print('\n'.join(failed) or f'The guard found all {len(VIOLATIONS)} violations and nothing else.')
    return bool(failed)


if __name__ == '__main__':
    sys.exit(main())
