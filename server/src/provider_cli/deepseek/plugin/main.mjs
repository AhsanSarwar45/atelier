// Atelier's plugin for DeepSeek Harness. The program's last argument says what
// it is started for.

import { signIn, signOut } from './account.mjs';
import { chats } from './acp.mjs';
import { answerOnce } from './once.mjs';

const WORK = { chat: chats, 'sign-in': signIn, 'sign-out': signOut, once: answerOnce };

export const name = 'atelier';
export const inject = [
  'agents',
  'approval',
  'commands',
  'credentials',
  'deepseekAccount',
  'fs',
  'jobs',
  'llm',
  'permissionPresets',
  'planMode',
  'sessionPersistence',
  'sessionProjections',
  'sessionQuery',
  'sessions',
  'skills',
  'subagents',
  'systemPrompt',
  'tools',
];

export function apply(ctx) {
  void WORK[process.argv.at(-1)](ctx).then(
    () => process.exit(0),
    (error) => {
      process.stderr.write(`${error?.message ?? error}\n`);
      process.exit(1);
    }
  );
}
