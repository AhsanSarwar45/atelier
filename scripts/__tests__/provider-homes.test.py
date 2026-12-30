"""A test server gets a folder of its own for every provider that has accounts."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROVIDERS = ROOT / 'scripts/providers'
HOMES = {file.parent.name: json.loads(file.read_text()) for file in PROVIDERS.glob('*/home.json')}


class ProviderHomes(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home, self.run_folder = Path(folder.name, 'home'), Path(folder.name, 'run')
        moved = {home['variable'] for home in HOMES.values()} | {'BEADS_E2E_REAL_HOMES'}
        self.env = {name: value for name, value in os.environ.items() if name not in moved} | {'HOME': str(self.home)}
        for name, home in HOMES.items():
            for file in home['login']:
                path = self.home / home['folder'] / file
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(f'the login of {name}')

    def homes(self, *words, **env):
        return subprocess.run([PROVIDERS / 'homes.py', *words], capture_output=True, text=True, env=self.env | env)

    def variables(self):
        return json.loads(self.homes('json', str(self.run_folder)).stdout)

    def test_every_provider_with_accounts_has_a_home(self):
        described = json.loads((ROOT / 'server/tests/fixtures/providers.json').read_text())['providers']
        self.assertEqual([], [one['provider'] for one in described if one['can']['accounts'] is True and one['provider'] not in HOMES])

    def test_every_folder_is_inside_the_run_and_holds_no_login(self):
        variables = self.variables()
        for name, home in HOMES.items():
            folder = Path(variables[home['variable']])
            self.assertEqual(folder, self.run_folder / name)
            for inside in home['make']:
                self.assertTrue((folder / inside).is_dir())
            for file in home['login']:
                self.assertFalse((folder / file).exists())
            if 'signedOut' in home:
                self.assertTrue((folder / home['signedOut']).is_file())
        real = json.loads(variables['BEADS_E2E_REAL_HOMES'])
        self.assertEqual(real, {name: str(self.home / home['folder']) for name, home in HOMES.items()})

    def test_a_shell_gets_the_same_variables(self):
        script = 'eval "$("$0" env "$1")"; python3 -I -c "import json, os; print(json.dumps(dict(os.environ)))"'
        seen = subprocess.run(['bash', '-c', script, PROVIDERS / 'homes.py', self.run_folder], capture_output=True, text=True, env=self.env)
        self.assertLessEqual(self.variables().items(), json.loads(seen.stdout).items())

    def test_a_run_can_hide_the_program_of_every_provider(self):
        hidden = dict(line.removeprefix('export ').split('=') for line in self.homes('no-programs', str(self.run_folder)).stdout.splitlines())
        for source in (ROOT / 'server/src/provider_cli').glob('*/mod.rs'):
            if 'program: Some(Program {' in (text := source.read_text()):
                self.assertTrue(any(f'"{name}"' in text for name in hidden), source.parent.name)
        self.assertFalse(any(Path(file).exists() for file in hidden.values()))

    def test_a_live_run_borrows_the_logins_and_gives_them_back(self):
        variables = self.variables()
        signed_in = self.homes('sign-in', str(self.run_folder), **variables)
        self.assertEqual((signed_in.returncode, signed_in.stderr), (0, ''))
        copies = [self.run_folder / name / file for name, home in HOMES.items() for file in home['login']]
        self.assertEqual({oct(copy.stat().st_mode & 0o777) for copy in copies}, {'0o600'})
        kept_out = [self.run_folder / name / home['signedOut'] for name, home in HOMES.items() if 'signedOut' in home]
        self.assertFalse(any(file.exists() for file in kept_out))
        self.homes('sign-out', str(self.run_folder), **variables)
        self.assertFalse(any(copy.exists() for copy in copies))
        self.assertTrue(all(file.exists() for file in kept_out))
        for name, home in HOMES.items():
            for file in home['login']:
                self.assertEqual((self.home / home['folder'] / file).read_text(), f'the login of {name}')

    def test_a_provider_that_is_not_signed_in_is_left_out(self):
        name, home = next((name, home) for name, home in HOMES.items() if home['login'])
        (self.home / home['folder'] / home['login'][0]).unlink()
        signed_in = self.homes('sign-in', str(self.run_folder), **self.variables())
        self.assertEqual(signed_in.returncode, 0)
        self.assertIn(f'{name} is not signed in', signed_in.stderr)

    def test_the_users_own_folder_is_refused(self):
        for name, home in HOMES.items():
            refused = self.homes('env', str(self.run_folder), '--fresh', **{home['variable']: str(self.run_folder / name)})
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn('the user\'s own program', refused.stderr)


if __name__ == '__main__':
    unittest.main()
