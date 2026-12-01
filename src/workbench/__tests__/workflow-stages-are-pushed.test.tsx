/**
 * Every chat row shows its workflow run's stage, so the sidebar always asks
 * for the stages, in every window. They were read every three seconds
 * whether or not any run was going: twenty reads a minute a window, each
 * parsing every running workflow's file. A run changes only where the server
 * writes it, and the server says so on the feed every window holds; the
 * stages are read once and again only when told, or after the feed comes back.
 */
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const asked: string[] = [];
let stage = 'Build';
vi.mock('@/lib/api', () => ({
  request: async (path: string) => {
    asked.push(path);
    const body = path.startsWith('/api/workbench/workflow-stages')
      ? { chats: { 'chat-1': { run: 'run-1', workflow: 'Ticket', stage, step: 1, steps: 3, status: 'running' } } }
      : { runs: [{ id: 'run-1', workflow: 'ticket', stage, status: 'running' }] };
    return { ok: true, status: 200, json: async () => body } as unknown as Response;
  },
}));

type Listener = { frame: (data: string) => void; dropped: () => void };
const listeners = new Set<Listener>();
vi.mock('@/workbench/live-wire', () => ({
  onWorkbench: (listener: Listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
}));

function say(frame: object) {
  for (const listener of listeners) listener.frame(JSON.stringify(frame));
}

async function settle() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetModules();
  asked.length = 0;
  listeners.clear();
  stage = 'Build';
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("a chat's workflow stage", () => {
  const stageReads = () => asked.filter((path) => path.startsWith('/api/workbench/workflow-stages')).length;
  async function shown() {
    const { useWorkflowStage } = await import('@/workbench/workflow-stage-chip');
    const hook = renderHook(() => useWorkflowStage('chat-1'));
    await settle();
    return hook;
  }

  it('is not read again while no run changes', async () => {
    await shown();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    const reads = stageReads();
    expect(reads, `workflow stages were read ${reads} times in 30 s with no run changing`).toBe(1);
  });

  it('is read again when a run changes, and shows the new stage', async () => {
    const hook = await shown();
    expect(hook.result.current?.stage).toBe('Build');
    stage = 'QA';
    say({ type: 'workflowRuns.changed', kind: 'workflowRuns.changed', projectPath: '/project' });
    await settle();
    expect(hook.result.current?.stage, 'the badge kept the old stage after the run moved').toBe('QA');
  });

  it('is read again when the feed comes back', async () => {
    await shown();
    const before = stageReads();
    say({ kind: 'snapshot', sessions: [] });
    await settle();
    expect(stageReads(), 'a run that moved while the feed was down is never shown').toBeGreaterThan(before);
  });
});

describe("a workflow's runs in settings", () => {
  const runReads = () => asked.filter((path) => path.startsWith('/api/workbench/workflow-runs')).length;
  async function shown() {
    const { useWorkflowRuns } = await import('@/components/settings/workflow-runs');
    const hook = renderHook(() => useWorkflowRuns('/project', 'ticket'));
    await settle();
    return hook;
  }

  it('are not read again while no run changes', async () => {
    await shown();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    const reads = runReads();
    expect(reads, `the runs list was read ${reads} times in 30 s with no run changing`).toBe(1);
  });

  it("are read again when one of this project's runs changes, and not for another project's", async () => {
    const hook = await shown();
    const first = runReads();
    say({ type: 'workflowRuns.changed', kind: 'workflowRuns.changed', projectPath: '/elsewhere' });
    await settle();
    expect(runReads(), "another project's run was read for").toBe(first);
    stage = 'QA';
    say({ type: 'workflowRuns.changed', kind: 'workflowRuns.changed', projectPath: '/project' });
    await settle();
    expect(runReads()).toBeGreaterThan(first);
    expect(hook.result.current.runs[0]?.stage).toBe('QA');
  });
});
