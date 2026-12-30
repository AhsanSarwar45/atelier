import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { patchAccounting } from './accounting.mjs';
import { patchLiveWindow } from './live-window.mjs';
import { patchModelIdentity } from './model-identity.mjs';
import { patchQuestionNotes } from './question-notes.mjs';
import { patchResumedSubagents } from './resumed-subagents.mjs';
import { patchSessionControls } from './session-controls.mjs';
import { patchStopAll } from './stop-all.mjs';
import { patchStopMain } from './stop-main.mjs';
import { patchTurnPhase } from './turn-phase.mjs';
import { patchUltracode } from './ultracode.mjs';
import { patchWorkflowMessages, patchWorkflowTasks } from './workflows.mjs';

/** Fail when a capability Atelier relies on is no longer where it was. */
function verify(source) {
  const code = readFileSync(join(source, 'src', 'acp-agent.ts'), 'utf8');
  for (const anchor of [
    'settingSources: ["user", "project", "local"],',
    '...(userProvidedOptions?.mcpServers || {}),',
    '...mcpServers,',
    'loadSession: true,',
    'resume: {},',
    'list: {},',
  ]) {
    if (!code.includes(anchor)) {
      throw new Error(`Claude ACP native capability changed at ${JSON.stringify(anchor)}; audit MCP/session parity`);
    }
  }
}

function rewrite(file, ...patches) {
  writeFileSync(file, patches.reduce((code, patch) => patch(code), readFileSync(file, 'utf8')));
}

export default {
  verify,
  patch(source) {
    const src = join(source, 'src');
    rewrite(join(src, 'acp-agent.ts'), patchUltracode, patchTurnPhase, patchLiveWindow, patchStopMain, patchStopAll, patchWorkflowMessages, patchModelIdentity);
    patchSessionControls(source);
    patchAccounting(source);
    rewrite(join(src, 'native-subagents.ts'), patchResumedSubagents);
    rewrite(join(src, 'async-tasks.ts'), patchWorkflowTasks);
    patchQuestionNotes(source);
  },
  typecheck: 'build',
  manifest: {
    compatibilityPatches: ['atelier-context-window', 'atelier-live-window', 'atelier-stop-main', 'atelier-stop-all', 'atelier-ultracode', 'atelier-workflows', 'atelier-native-subagent-control', 'atelier-child-accounting', 'atelier-native-question-notes'],
    verifiedCapabilities: ['native-mcp-config', 'session-resume'],
  },
};
