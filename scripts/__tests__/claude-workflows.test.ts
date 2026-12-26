/**
 * A dynamic workflow (the `Workflow` tool, used in ultracode) reaches the chat
 * while it runs.
 *
 * The SDK reports a workflow as a `local_workflow` task: `task_started`, then
 * `task_progress` with its phases and agents, then `task_notification`.
 * Upstream reports tasks only to a client that declares `asyncTasks`, which
 * would also change how background commands are reported, and it drops
 * `workflow_progress` for every client. So a workflow showed 0 tokens and
 * never ended.
 *
 * `claude-async-tasks.ts.txt` is upstream `src/async-tasks.ts` at
 * claude-agent-acp v0.73.0 (ea7076c0), unchanged. `claude-workflow-events.jsonl`
 * is what Claude Code 2.1.358 streamed for a two-agent workflow (2026-12-26).
 */
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

type Update = Record<string, unknown> & { sessionUpdate: string };
type Message = Record<string, unknown> & { subtype: string };
type Entry = Record<string, unknown> & { type: string };
type Runtime = {
  enabled: boolean;
  taskStarted(message: unknown): Promise<void>;
  taskProgress(message: unknown): Promise<void>;
  taskUpdated(id: string, patch: unknown): Promise<void>;
  taskNotification(message: unknown): Promise<void>;
  backgroundTasksChanged(tasks: unknown): Promise<void>;
};
type Patch = {
  patchClaudeWorkflowTasks(source: string): string;
  patchClaudeWorkflowMessages(source: string): string;
};

const FIXTURES = join(__dirname, 'fixtures');
const UPSTREAM = readFileSync(join(FIXTURES, 'claude-async-tasks.ts.txt'), 'utf8');
const EVENTS = readFileSync(join(FIXTURES, 'claude-workflow-events.jsonl'), 'utf8')
  .trim().split('\n').map((line) => JSON.parse(line) as Message);
const WORKFLOW = 'we90zo3l4';

async function patch(): Promise<Patch> {
  const file = join(__dirname, '..', 'claude-workflows.mjs');
  if (!existsSync(file)) throw new Error('claude-acp has no workflow patch');
  return (await import(/* @vite-ignore */ pathToFileURL(file).href)) as Patch;
}

function compile<T>(source: string): T {
  const code = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports = {} as T;
  new Function('exports', 'require', code)(exports, () => ({}));
  return exports;
}

/** Plays SDK messages into a runtime whose client did not declare `asyncTasks`. */
async function play(messages: Message[]): Promise<Update[]> {
  const { AsyncTaskRuntime } = compile<{
    AsyncTaskRuntime: new (enabled: boolean, session: string, publish: (n: { update: Update }) => Promise<void>) => Runtime;
  }>((await patch()).patchClaudeWorkflowTasks(UPSTREAM));
  const updates: Update[] = [];
  const runtime = new AsyncTaskRuntime(false, 'root', async (n) => void updates.push(n.update));
  expect(runtime.enabled).toBe(false);
  for (const message of messages) {
    if (message.subtype === 'task_started') await runtime.taskStarted(message);
    if (message.subtype === 'task_progress') await runtime.taskProgress(message);
    if (message.subtype === 'task_updated') await runtime.taskUpdated(message.task_id as string, message.patch);
    if (message.subtype === 'task_notification') await runtime.taskNotification(message);
    if (message.subtype === 'background_tasks_changed') await runtime.backgroundTasksChanged(message.tasks);
  }
  return updates;
}

/** The phases and agents an update carries. */
const progressOf = (update: Update | undefined): Entry[] =>
  ((update?._meta as Record<string, unknown> | undefined)?.['atelier.dev/workflow'] ?? []) as Entry[];
const agentsOf = (update: Update | undefined) => progressOf(update).filter((entry) => entry.type === 'workflow_agent');

describe('a dynamic workflow', () => {
  it('is reported from start to finish', async () => {
    const updates = await play(EVENTS);
    const [started] = updates;
    expect(started).toMatchObject({
      sessionUpdate: 'async_task_spawned', asyncTaskId: WORKFLOW, taskType: 'workflow',
      toolCallId: 'toolu_016nNTVkXwVZY8bgpcV8oVWD', description: 'Two agents each run one short command',
    });
    const last = updates.filter((u) => u.sessionUpdate === 'async_task_progress').at(-1);
    expect(last?.usage).toEqual({ totalTokens: 37246, toolUses: 2, durationMs: 11503 });
    const ends = updates.filter((u) => u.sessionUpdate === 'async_task_state_update');
    expect(ends.map((u) => u.state)).toEqual(['completed']);
  });

  it('is reported with its phases and agents', async () => {
    const progress = (await play(EVENTS)).filter((u) => u.sessionUpdate === 'async_task_progress');
    expect(progressOf(progress[0]).filter((e) => e.type === 'workflow_phase').map((e) => e.title)).toEqual(['First', 'Second']);
    expect(agentsOf(progress[0])).toMatchObject([{ label: 'first-echo', state: 'start' }]);
    expect(agentsOf(progress.at(-1))).toMatchObject([
      { label: 'first-echo', state: 'done', tokens: 18623 },
      { label: 'second-echo', state: 'done', tokens: 18623 },
    ]);
  });

  it('keeps its agents when a message carries only their tool call counts', async () => {
    const only = EVENTS.findIndex((m) => m.workflow_agent_tool_calls !== undefined);
    const updates = await play(EVENTS.slice(0, only + 1));
    expect(agentsOf(updates.at(-1))).toMatchObject([{ label: 'first-echo', state: 'start', toolCalls: 1 }]);
  });

  it('does not change how a background command is reported', async () => {
    const updates = await play(EVENTS);
    expect(updates.length).toBeGreaterThan(0);
    expect(new Set(updates.map((u) => u.asyncTaskId))).toEqual(new Set([WORKFLOW]));
  });

  it('has its phases and agents passed on by the message loop', async () => {
    const loop = `
export async function handle(asyncTasks: { taskProgress(m: unknown): Promise<void> }, message: any) {
            switch (message.subtype) {
              case "task_progress":
                await asyncTasks.taskProgress({
                  task_id: message.task_id,
                  description: message.description,
                  summary: message.summary,
                  last_tool_name: message.last_tool_name,
                  usage: message.usage,
                });
                break;
            }
}`;
    const { patchClaudeWorkflowMessages } = await patch();
    const { handle } = compile<{ handle(tasks: unknown, message: unknown): Promise<void> }>(patchClaudeWorkflowMessages(loop));
    const passed: Message[] = [];
    for (const message of EVENTS) await handle({ taskProgress: async (m: Message) => void passed.push(m) }, message);
    expect(passed[0]!.workflow_progress).toHaveLength(3);
    expect(passed[1]!.workflow_agent_tool_calls).toEqual([{ index: 1, toolCalls: 1 }]);
  });

  it('fails the build when upstream changes', async () => {
    const { patchClaudeWorkflowTasks, patchClaudeWorkflowMessages } = await patch();
    expect(() => patchClaudeWorkflowTasks(UPSTREAM.replace('async taskProgress(', 'async taskAdvanced('))).toThrow(/anchors changed/);
    expect(() => patchClaudeWorkflowMessages('')).toThrow(/anchors changed/);
  });
});
