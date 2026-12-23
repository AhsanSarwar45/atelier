/**
 * A chat at work changes state many times a second (thinking, running a tool,
 * writing), and nothing a list of chats or the tray shows can change with
 * those steps: a worker that is thinking is the same worker when it runs a
 * tool, and nothing is owed to the user until a chat stops or asks. Both
 * read the whole of something from the server, the project's chat list (and
 * git with it) or every chat's notifications, and both asked again on every
 * step, in every open window: about thirty list reads and eighty tray reads a
 * minute on an idle screen. A step must not ask; a chat starting, stopping or
 * asking still does.
 */
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const asked: string[] = [];
vi.mock('@/lib/api', () => ({
  request: async (path: string) => {
    asked.push(path);
    return { ok: true, status: 200, json: async () => [] } as unknown as Response;
  },
}));

let live: Record<string, unknown>[] = [];
vi.mock('@/workbench/live', () => ({ useLiveSessions: () => live }));
vi.mock('@/workbench/live-wire', () => ({ onWorkbench: () => () => undefined, onChanges: () => () => undefined }));

function aChat(id: string, state: string) {
  return { id, state, provider: 'claude', projectId: 'project-1', projectPath: '/project', externalId: null, model: null };
}

const WORKING = ['thinking', 'running_tool', 'streaming'];

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

beforeEach(() => {
  asked.length = 0;
  live = [aChat('orchestrator', 'thinking'), aChat('worker-1', 'thinking')];
});

afterEach(() => cleanup());

describe("an orchestrator's workers", () => {
  async function opened() {
    const { useWorkerLinks } = await import('@/workbench/workers-section');
    const hook = renderHook(() => useWorkerLinks('project-1', '/project', 'orchestrator'));
    await settle();
    return hook;
  }
  const listReads = () => asked.filter((path) => path.startsWith('/api/workbench/restore')).length;

  it('are not read again while a chat of the project only moves between working steps', async () => {
    const hook = await opened();
    const first = listReads();
    for (let step = 0; step < 30; step++) {
      live = [aChat('orchestrator', WORKING[step % 3]), aChat('worker-1', WORKING[(step + 1) % 3])];
      hook.rerender();
      await settle();
    }
    const again = listReads() - first;
    expect(again, `the project's chat list was read ${again} times for 30 working steps`).toBe(0);
  });

  it('are read again when a new chat starts in the project', async () => {
    const hook = await opened();
    const first = listReads();
    live = [...live, aChat('worker-2', 'starting')];
    hook.rerender();
    await settle();
    expect(listReads()).toBeGreaterThan(first);
  });
});

describe('the tray', () => {
  async function opened() {
    const { useNotifications } = await import('@/workbench/notifications');
    const hook = renderHook(() => useNotifications());
    await settle();
    return hook;
  }
  const trayReads = () => asked.filter((path) => path === '/api/workbench/notifications').length;

  it('is not read again while chats only move between working steps', async () => {
    const hook = await opened();
    const first = trayReads();
    for (let step = 0; step < 30; step++) {
      live = [aChat('orchestrator', WORKING[step % 3]), aChat('worker-1', WORKING[(step + 1) % 3])];
      hook.rerender();
      await settle();
    }
    const again = trayReads() - first;
    expect(again, `the tray was read ${again} times for 30 working steps`).toBe(0);
  });

  it('is read again when a chat stops or asks', async () => {
    const hook = await opened();
    const first = trayReads();
    live = [aChat('orchestrator', 'idle'), aChat('worker-1', 'thinking')];
    hook.rerender();
    await settle();
    const afterStop = trayReads();
    expect(afterStop).toBeGreaterThan(first);
    live = [aChat('orchestrator', 'idle'), aChat('worker-1', 'waiting_permission')];
    hook.rerender();
    await settle();
    expect(trayReads()).toBeGreaterThan(afterStop);
  });
});
