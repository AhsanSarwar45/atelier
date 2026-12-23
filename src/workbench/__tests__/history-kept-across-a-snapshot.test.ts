import { act, renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { EMPTY, type SessionView } from '@/workbench/fold';
import { useSession } from '@/workbench/use-session';

let stream: { snapshot(data: string): void };
vi.mock('@/workbench/live-wire', () => ({
  onChat: (_id: string, next: typeof stream) => { stream = next; return () => {}; },
}));

function snapshot(ids: string[], rest: Partial<SessionView> = {}) {
  const items = ids.map(id => ({ kind: 'message', id, role: 'user', text: id, images: [], done: true, parentId: null }));
  act(() => stream.snapshot(JSON.stringify({ ...EMPTY, items, ...rest })));
}

describe('transcript history after a snapshot', () => {
  it('replaces older pages and the cursor together when the chat changes', () => {
    const { result } = renderHook(() => useSession('overlap'));
    snapshot(['page-back-1', 'page-back-2', 'window-1', 'window-2'], {
      historyCursor: 11, hasOlder: true, lastSeq: 8,
    });
    snapshot(['window-1', 'window-2', 'window-3'], { historyCursor: 40, hasOlder: true, lastSeq: 9 });
    expect(result.current.items.map(item => item.id)).toEqual(['window-1', 'window-2', 'window-3']);
    expect(result.current).toMatchObject({ historyCursor: 40, hasOlder: true, lastSeq: 9 });
  });

  it('shows one copy of rows shared by the two pages', () => {
    const { result } = renderHook(() => useSession('same-start'));
    snapshot(['window-1', 'window-2'], { lastSeq: 2 });
    snapshot(['window-1', 'window-2', 'window-3'], { lastSeq: 3 });
    expect(result.current.items.map(item => item.id)).toEqual(['window-1', 'window-2', 'window-3']);
  });

  it('uses the latest page when the two pages do not overlap', () => {
    const { result } = renderHook(() => useSession('disjoint'));
    snapshot(['long-ago-1', 'long-ago-2'], { lastSeq: 2 });
    snapshot(['much-later-1', 'much-later-2'], { lastSeq: 12 });
    expect(result.current.items.map(item => item.id)).toEqual(['much-later-1', 'much-later-2']);
  });

  it('shows the first page on a fresh open', () => {
    const { result } = renderHook(() => useSession('fresh'));
    snapshot(['window-1']);
    expect(result.current.items.map(item => item.id)).toEqual(['window-1']);
  });
});
