import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { useTasks } from '@/workbench/tasks/use-tasks';

const watched: Array<{ repo: string; tell: () => void }> = [];
vi.mock('@/workbench/live-wire', async (original) => ({
  ...(await original<typeof import('@/workbench/live-wire')>()),
  onWorkbench: () => () => {},
  onChanges: () => () => {},
  onRepository: (repo: string, tell: () => void) => {
    const entry = { repo, tell };
    watched.push(entry);
    return () => { watched.splice(watched.indexOf(entry), 1); };
  },
}));
let answer: unknown[] = [];
const list = vi.fn(async () => answer);
vi.mock('@/lib/api', async (original) => ({
  ...(await original<typeof import('@/lib/api')>()),
  tasks: { list: (...args: unknown[]) => list(...(args as [])) },
}));

afterEach(() => { vi.useRealTimers(); list.mockClear(); answer = []; });

describe('Merged follows a merge', () => {
  it('reads the tasks again when the repository changes while a finished task is unmerged', async () => {
    answer = [{ number: 1, status: 'done', merged: false }];
    vi.useFakeTimers();
    const { unmount } = renderHook(() => useTasks('p1', null, '/repo'));
    await act(async () => { await vi.runAllTimersAsync(); });
    const before = list.mock.calls.length;
    expect(watched.map((w) => w.repo)).toEqual(['/repo']);
    act(() => { watched[0].tell(); watched[0].tell(); });
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    expect(list.mock.calls.length).toBe(before + 1);
    unmount();
    expect(watched).toHaveLength(0);
  });

  it('does not watch the repository while no finished task waits on a merge', async () => {
    answer = [{ number: 1, status: 'done', merged: true }, { number: 2, status: 'in_progress', merged: null }];
    vi.useFakeTimers();
    renderHook(() => useTasks('p1', null, '/repo'));
    await act(async () => { await vi.runAllTimersAsync(); });
    expect(list).toHaveBeenCalledTimes(1);
    expect(watched).toHaveLength(0);
  });

  it('watches nothing without a repository', () => {
    renderHook(() => useTasks('p1'));
    expect(watched).toHaveLength(0);
  });
});
