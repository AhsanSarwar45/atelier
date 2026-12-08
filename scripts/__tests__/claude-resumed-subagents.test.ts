/**
 * A subagent restarted with `SendMessage` reaches the chat.
 *
 * The SDK restarts a finished background subagent when the main agent sends
 * it a message. Its `task_started` names the `SendMessage` call, not an
 * Agent call, and its messages still carry the ORIGINAL Agent call's id
 * (measured 2026-12-04, SDK 0.3.257). Upstream announces a child only for an
 * Agent/Task call, and drops messages for a child that already finished, so
 * the restarted subagent's whole second run never reached the chat.
 *
 * The fixture is upstream `src/native-subagents.ts` at claude-agent-acp
 * v0.73.0 (ea7076c0), unchanged.
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

import { patchClaudeResumedSubagents } from '../claude-resumed-subagents.mjs';

type Notification = { sessionId: string; update: Record<string, unknown> };
type Runtime = {
  route(notification: Notification, deliver: (n: Notification) => Promise<void>): Promise<Notification | null>;
  taskStarted(
    task: { taskId: string; toolUseId?: string; subagentType?: string; description?: string; prompt?: string },
    deliver: (n: Notification) => Promise<void>,
  ): Promise<void>;
  finishTask(taskId: string, status: string, deliver: (n: Notification) => Promise<void>, toolUseId?: string): Promise<void>;
};
type Module = { NativeSubagentRuntime: new (...args: unknown[]) => Runtime };

const UPSTREAM = readFileSync(join(__dirname, 'fixtures', 'claude-native-subagents.ts.txt'), 'utf8');

function load(): Module {
  const compiled = ts.transpileModule(patchClaudeResumedSubagents(UPSTREAM), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports = {} as Module;
  new Function('exports', 'require', compiled)(exports, () => ({}));
  return exports;
}

function runtime() {
  const published: Notification[] = [];
  const delivered: Notification[] = [];
  const publish = async (n: Notification) => void published.push(n);
  const deliver = async (n: Notification) => void delivered.push(n);
  const { NativeSubagentRuntime } = load();
  const router = new NativeSubagentRuntime(true, 'root', {}, publish, { log: () => {} });
  return { router, published, delivered, deliver };
}

const control = (id: string): Notification => ({
  sessionId: 'root',
  update: { sessionUpdate: 'tool_call', toolCallId: id, rawInput: { description: 'Audit login', subagent_type: 'Explore' }, _meta: { claudeCode: { toolName: 'Agent' } } },
});
const sendMessage = (id: string, to: string): Notification => ({
  sessionId: 'root',
  update: { sessionUpdate: 'tool_call', toolCallId: id, rawInput: { to, message: 'Check the logout path too' }, _meta: { claudeCode: { toolName: 'SendMessage' } } },
});
const said = (parent: string, text: string): Notification => ({
  sessionId: 'root',
  update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text }, _meta: { claudeCode: { parentToolUseId: parent } } },
});
const spawned = (published: Notification[]) => published.filter((n) => n.update.sessionUpdate === 'subagent_spawned');

describe('a subagent restarted with SendMessage', () => {
  it('is announced again under the same id, marked as resumed, and its messages reach it', async () => {
    const { router, published, deliver } = runtime();
    await router.route(control('toolu_agent'), deliver);
    await router.taskStarted({ taskId: 'a1', toolUseId: 'toolu_agent', subagentType: 'Explore', description: 'Audit login' }, deliver);
    expect((await router.route(said('toolu_agent', 'first run'), deliver))?.sessionId).toBe('a1');
    await router.finishTask('a1', 'completed', deliver, 'toolu_agent');

    expect(await router.route(sendMessage('toolu_send', 'a1'), deliver)).not.toBeNull();
    await router.taskStarted({ taskId: 'a1', toolUseId: 'toolu_send', subagentType: 'Explore', description: 'Audit login' }, deliver);

    const again = spawned(published);
    expect(again).toHaveLength(2);
    expect(again[1]!.update.subagentSessionId).toBe('a1');
    expect(again[1]!.sessionId).toBe('root');
    expect((again[1]!.update._meta as Record<string, unknown> | undefined)?.['atelier.dev/resumed']).toBe(true);

    // The second run's messages still carry the first Agent call's id.
    expect((await router.route(said('toolu_agent', 'second run'), deliver))?.sessionId).toBe('a1');

    await router.finishTask('a1', 'completed', deliver, 'toolu_send');
    const ends = published.filter((n) => n.update.sessionUpdate === 'subagent_state_update');
    expect(ends).toHaveLength(2);
  });

  it('reaches the chat in a new adapter process that never saw the first run', async () => {
    const { router, published, deliver, delivered } = runtime();
    expect(await router.route(sendMessage('toolu_send', 'a1'), deliver)).not.toBeNull();
    await router.taskStarted({ taskId: 'a1', toolUseId: 'toolu_send', subagentType: 'Explore', description: 'Audit login' }, deliver);

    const again = spawned(published);
    expect(again).toHaveLength(1);
    expect(again[0]!.update.subagentSessionId).toBe('a1');
    expect((again[0]!.update._meta as Record<string, unknown> | undefined)?.['atelier.dev/resumed']).toBe(true);

    // An Agent call this process never saw: the one subagent being restarted owns it.
    const routed = await router.route(said('toolu_from_before', 'second run'), deliver);
    const reached = routed ?? delivered.at(-1);
    expect(reached?.sessionId).toBe('a1');
  });

  it('leaves a message for an unknown Agent call alone while no subagent is being restarted', async () => {
    const { router, deliver, delivered } = runtime();
    expect(await router.route(said('toolu_unknown', 'early'), deliver)).toBeNull();
    expect(delivered).toHaveLength(0);
  });

  it('fails the build when the upstream router changes', () => {
    expect(() => patchClaudeResumedSubagents(UPSTREAM.replace('async taskStarted(', 'async taskBegan('))).toThrow(/anchors changed/);
  });
});
