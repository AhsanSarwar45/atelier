"""Additional regression coverage for initialization and caller restrictions."""
import subprocess
import unittest

from check import CLI, execute
from sandbox import sandbox


class Delegation(unittest.TestCase):
    def test_invalid_input_does_not_create_a_chat_or_consume_the_request(self):
        with sandbox(CLI) as s:
            before = execute(s, 'chat list')
            request = 'chat create --request-id assignment'
            execute(s, request + ' --output-style missing', fail='unknown_output_style')
            self.assertEqual(len(execute(s, 'chat list')), len(before))
            chat = execute(s, request)
            self.assertEqual(execute(s, request)['id'], chat['id'])
            self.assertEqual(len(execute(s, 'chat list')), len(before) + 1)

    def test_delegated_policy_applies_to_other_command_forms(self):
        with sandbox(CLI) as s:
            execute(s, f'worker enable --provider {s.provider} --account {s.account}')
            worker = execute(s, 'worker start --text "Read the brief"')['id']
            execute(s, 'permissions set --chat self --deny settings.global,file.write')
            child = execute(s, 'chat create')['id']
            s.env['ATELIER_CHAT_SESSION_ID'] = child
            self.assertCountEqual(execute(s, 'permissions show self')['denied'],
                                  ['settings.global', 'file.write'])
            execute(s, f'chat set {worker} --title Changed', fail='permission_denied')
            execute(s, f'settings set chat.effort high --chat {worker}', fail='permission_denied')
            result = subprocess.run([CLI, 'settings', 'set', 'search'], cwd=s.project, env=s.env,
                                    text=True, capture_output=True, input='{}', timeout=4)
            self.assertEqual(result.returncode, 1)
            self.assertIn('settings.global', result.stderr)


if __name__ == '__main__':
    unittest.main()
