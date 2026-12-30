import ts from 'typescript';
import { expect, it } from 'vitest';

// The upstream shapes the patch adds to, cut down to what they do.
const upstream = `
type NewSessionRequest = unknown;
type NewSessionResponse = unknown;
const RequestError = { invalidParams: (_raw: unknown, text: string) => new Error(text) };
export class Agent {
  sessions: Record<string, any> = {};
  async cancel(params: { sessionId: string }): Promise<void> {
    await this.sessions[params.sessionId].query.interrupt();
  }
  async newSession(params: NewSessionRequest): Promise<NewSessionResponse> {
    return params;
  }
}
export const routes: string[] = [];
const methods = { agent: { session: { new: "session/new" } } };
const agent = new Agent();
const router = { onRequest(name: string, ..._rest: unknown[]) { routes.push(name); return router; } };
router
    .onRequest(methods.agent.session.new, (ctx) => agent.newSession(ctx.params))
;
`;

/** A chat with a turn, a subagent and a background command. The SDK's interrupt leaves the command running. */
function chat() {
  const tasks = new Map([['subagent', { isSubagent: true }], ['command', { isSubagent: false }]]);
  const session = {
    liveBackgroundTasks: tasks,
    working: true,
    query: {
      interrupt: async () => {
        session.working = false;
        tasks.delete('subagent');
      },
      stopTask: async (id: string) => {
        if (!tasks.delete(id)) throw new Error(`No task ${id}`);
      },
    },
  };
  return session;
}

it("Stop ends the Claude agent's turn, its subagents and its background commands", async () => {
  const file = '../providers/claude/adapter/stop-all.mjs';
  const patch = await import(/* @vite-ignore */ file).catch(() => null);
  expect(patch, 'NO_STOP_ALL the adapter only interrupts the turn').not.toBeNull();
  const compiled = ts.transpileModule(patch.patchStopAll(upstream), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports: Record<string, any> = {};
  new Function('exports', compiled)(exports);
  const agent = new exports.Agent();
  const session = chat();
  agent.sessions.s = session;
  await agent.atelierStopAll({ sessionId: 's' });
  expect([session.working, [...session.liveBackgroundTasks.keys()]]).toEqual([false, []]);
  expect(exports.routes).toContain('_atelier/session/stop-all');
  await expect(agent.atelierStopAll({ sessionId: 'nobody' })).rejects.toThrow(/Unknown session/);
});
