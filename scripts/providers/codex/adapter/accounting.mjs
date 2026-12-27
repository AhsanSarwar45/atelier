// Report what a subagent spent, for the turn it is in.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchAccounting(source) {
  const types = join(source, 'src', 'subagents', 'AcpSubagents.ts');
  let code = readFileSync(types, 'utf8');
  const stateType = `export type SubagentStateUpdate = {
    sessionUpdate: "subagent_state_update";
    subagentSessionId: string;
    state: SubagentState;
    _meta?: Record<string, unknown> | null;
};`;
  if (code.split(stateType).length - 1 !== 1) {
    throw new Error('codex-acp subagent update union changed; audit child accounting parity');
  }
  code = code.replace(stateType, `${stateType}

export type SubagentUsageUpdate = {
    sessionUpdate: "subagent_usage_update";
    subagentSessionId: string;
    usage: { seconds: number; tokens: number; calls: number };
    _meta?: Record<string, unknown> | null;
};`);
  const union = `    | SubagentSpawnedUpdate
    | SubagentStateUpdate;`;
  if (code.split(union).length - 1 !== 1) {
    throw new Error('codex-acp subagent union members changed; audit child accounting parity');
  }
  code = code.replace(union, `    | SubagentSpawnedUpdate
    | SubagentStateUpdate
    | SubagentUsageUpdate;`);
  writeFileSync(types, code);

  const router = join(source, 'src', 'subagents', 'CodexSubagentEventRouter.ts');
  code = readFileSync(router, 'utf8');
  const importAnchor = `import type {SubagentState} from "./AcpSubagents";`;
  if (code.split(importAnchor).length - 1 !== 1) {
    throw new Error('codex-acp subagent router imports changed; audit child accounting parity');
  }
  code = code.replace(importAnchor, `import type {SubagentState} from "./AcpSubagents";
import {toTokenCount, type TokenCount} from "../TokenCount";`);
  const childType = `    terminalState?: SubagentState;
};`;
  if (code.split(childType).length - 1 !== 1) {
    throw new Error('codex-acp native child state changed; audit child accounting parity');
  }
  code = code.replace(childType, `    terminalState?: SubagentState;
    usage?: TokenCount;
};`);
  const itemGate = `        if (notification.method !== "item/started" && notification.method !== "item/completed") {
            return false;
        }`;
  if (code.split(itemGate).length - 1 !== 1) {
    throw new Error('codex-acp child notification filter changed; audit child accounting parity');
  }
  code = code.replace(itemGate, `        if (notification.method === "thread/tokenUsage/updated" && this.isKnownChild(notification.params.threadId)) {
            const child = this.children.get(notification.params.threadId);
            if (child) {
                // "last" is this child generation's current turn. "total"
                // spans earlier resumed generations and would bill them again.
                child.usage = toTokenCount(notification.params.tokenUsage.last);
                await this.session.update({
                    sessionUpdate: "subagent_usage_update",
                    subagentSessionId: child.sessionId,
                    usage: {seconds: 0, tokens: child.usage.totalTokens, calls: 0},
                }, child.parentSessionId);
            }
            return true;
        }
${itemGate}`);
  const terminalUpdate = `                subagentSessionId: child.sessionId,
                state,
            }, child.parentSessionId);`;
  if (code.split(terminalUpdate).length - 1 !== 1) {
    throw new Error('codex-acp terminal child update changed; audit child accounting parity');
  }
  code = code.replace(terminalUpdate, `                subagentSessionId: child.sessionId,
                state,
                ...(child.usage ? { _meta: { "atelier.dev/usage": {
                    seconds: 0, tokens: child.usage.totalTokens, calls: 0,
                } } } : {}),
            }, child.parentSessionId);`);
  writeFileSync(router, code);
}
