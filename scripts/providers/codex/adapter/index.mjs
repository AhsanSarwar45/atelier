import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { patchAccounting } from './accounting.mjs';
import { patchAppServerTransport } from './app-server-transport.mjs';
import { patchModelCatalog } from './model-catalog.mjs';
import { patchQuestionNotes } from './question-notes.mjs';
import { patchSessionPolicy } from './session-policy.mjs';
import { patchStopAll } from './stop-all.mjs';
import { patchSubagentControl } from './subagent-control.mjs';

/** Fail when a capability Atelier relies on is no longer where it was. */
function verify(source) {
  const client = readFileSync(join(source, 'src', 'CodexAcpClient.ts'), 'utf8');
  for (const anchor of [
    '...mergeGatewayConfig(this.config, this.gatewayConfig),',
    'if (mcpServers.length === 0) {\n            return configWithWorkspaceRoots;\n        }',
  ]) {
    if (!client.includes(anchor)) {
      throw new Error(`Codex ACP native MCP inheritance changed at ${JSON.stringify(anchor)}; audit provider config parity`);
    }
  }
  const server = readFileSync(join(source, 'src', 'CodexAcpServer.ts'), 'utf8');
  for (const anchor of ['loadSession: true,', 'resume: { }', 'list: { }']) {
    if (!server.includes(anchor)) {
      throw new Error(`Codex ACP session capability changed at ${JSON.stringify(anchor)}; audit resume parity`);
    }
  }
}

export default {
  verify,
  patch(source) {
    patchAppServerTransport(source);
    patchSessionPolicy(source);
    patchSubagentControl(source);
    patchStopAll(source);
    patchAccounting(source);
    const model = join(source, 'src', 'ModelConfigOption.ts');
    const server = join(source, 'src', 'CodexAcpServer.ts');
    const catalog = patchModelCatalog(readFileSync(model, 'utf8'), readFileSync(server, 'utf8'));
    writeFileSync(model, catalog.model);
    writeFileSync(server, catalog.server);
    patchQuestionNotes(source);
  },
  typecheck: 'typecheck',
  manifest: {
    compatibilityPatches: ['app-server-stdio', 'bun-child-process-bridge', 'jsonrpc-2-framing', 'atelier-session-policy', 'atelier-native-subagent-control', 'atelier-stop-all', 'atelier-child-accounting', 'atelier-native-question-notes'],
    verifiedCapabilities: ['native-mcp-config', 'session-resume'],
  },
};
