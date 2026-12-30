import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { EMPTY } from '@/workbench/fold';
import { useLiveSessions } from '@/workbench/live';
import type { WbpEvent } from '@/workbench/protocol';
import { useSession } from '@/workbench/use-session';

let sidebar: { frame(data: string): void };
let listener: { snapshot(data: string): void; event(data: string): void; error?(data: string): void } | null = null;
vi.mock('@/workbench/live-wire', () => ({
  onWorkbench: (next: typeof sidebar) => { sidebar = next; return () => {}; },
  onChat: (_id: string, next: typeof listener) => { listener = next; return () => {}; },
}));
vi.mock('@/lib/api', () => ({ request: vi.fn() }));

function sidebarEvent(event: WbpEvent) {
  sidebar.frame(JSON.stringify({ kind: 'event', event }));
}

const opened = {
  ...EMPTY,
  items: [{ kind: 'message' as const, id: 'm1', role: 'assistant' as const, text: 'kept ready', images: [], status: 'done' as const }],
  lastSeq: 3,
};

describe('the browser session cache', () => {
  beforeEach(() => { listener = null; });

  it('reopens a chat from memory before any new snapshot arrives', () => {
    const first = renderHook(() => useSession('cache-reopen'));
    act(() => listener!.snapshot(JSON.stringify(opened)));
    expect(first.result.current.items[0]?.id).toBe('m1');
    first.unmount();

    const reopened = renderHook(() => useSession('cache-reopen'));
    expect(reopened.result.current.items[0]?.id).toBe('m1');
  });

  it('shows a snapshot failure while the native relay retries', () => {
    const opened = renderHook(() => useSession('cache-retrying'));
    act(() => listener!.error?.(JSON.stringify({ error: 'Could not load this conversation' })));
    expect(opened.result.current.loading).toBe(true);
    expect(opened.result.current.error).toBe('Could not load this conversation');

    act(() => listener!.snapshot(JSON.stringify(EMPTY)));
    expect(opened.result.current.loading).toBe(false);
    expect(opened.result.current.error).toBeNull();
  });

  it('keeps the last confirmed page until the reopened chat receives a snapshot', () => {
    renderHook(useLiveSessions);
    const first = renderHook(() => useSession('cache-background'));
    act(() => listener!.snapshot(JSON.stringify(opened)));
    first.unmount();

    act(() => sidebarEvent({
      type: 'message.started', sessionId: 'cache-background', seq: 5, at: '', messageId: 'm2', role: 'assistant',
    }));
    const reopened = renderHook(() => useSession('cache-background'));
    expect(reopened.result.current.items.map(item => item.id)).toEqual(['m1']);
    expect(reopened.result.current.lastSeq).toBe(3);
    act(() => listener!.snapshot(JSON.stringify({
      ...opened, items: [...opened.items, { ...opened.items[0], id: 'm2' }], lastSeq: 5,
    })));
    expect(reopened.result.current.items.map(item => item.id)).toEqual(['m1', 'm2']);
  });

  it('lets the ordered chat feed own a transcript while its pane is mounted', () => {
    renderHook(useLiveSessions);
    const { result } = renderHook(() => useSession('cache-open'));
    act(() => listener!.snapshot(JSON.stringify({ ...EMPTY, lastSeq: 1 })));

    act(() => sidebarEvent({
      type: 'text.delta', sessionId: 'cache-open', seq: 3, at: '', messageId: 'm2', text: 'in order',
    }));
    act(() => {
      listener!.event(JSON.stringify({
        type: 'message.started', sessionId: 'cache-open', seq: 2, at: '', messageId: 'm2', role: 'assistant',
      }));
      listener!.event(JSON.stringify({
        type: 'text.delta', sessionId: 'cache-open', seq: 3, at: '', messageId: 'm2', text: 'in order',
      }));
    });

    expect(result.current.items).toHaveLength(1);
    expect(result.current.items[0]?.kind === 'message' && result.current.items[0].text).toBe('in order');
  });

  it('discards the history cursor when the stream resets the transcript', () => {
    const sessionId = 'reset-history';
    const { result } = renderHook(() => useSession(sessionId));
    act(() => listener!.snapshot(JSON.stringify({ ...opened, hasOlder: true, historyCursor: 2 })));
    act(() => listener!.event(JSON.stringify({ type: 'transcript.reset', sessionId, seq: 4, at: '' })));
    expect(result.current).toMatchObject({ items: [], historyCursor: null, hasOlder: false, loadOlder: null });
  });

  it('shows no row from the previous chat while the next snapshot is loading', () => {
    const { result, rerender } = renderHook(
      ({ id }: { id: string }) => useSession(id),
      { initialProps: { id: 'isolation-first' } },
    );
    act(() => listener!.snapshot(JSON.stringify({
      ...opened,
      items: [{ ...opened.items[0]!, text: 'belongs only to the first chat' }],
    })));
    expect(result.current.items[0]?.kind === 'message' && result.current.items[0].text).toBe(
      'belongs only to the first chat',
    );

    rerender({ id: 'isolation-second' });

    expect(result.current.items).toEqual([]);
  });

  it('rejects an event whose immutable session identity is not this cache', () => {
    const { result } = renderHook(() => useSession('cache-owner'));
    act(() => listener!.event(JSON.stringify({
      type: 'message.started',
      sessionId: 'foreign-owner',
      seq: 99,
      at: '',
      messageId: 'foreign-message',
      role: 'assistant',
    })));

    expect(result.current.items).toEqual([]);
    expect(result.current.lastSeq).toBe(0);
  });

  it('folds an identical replayed sequence only once', () => {
    const { result } = renderHook(() => useSession('replay-owner'));
    act(() => listener!.snapshot(JSON.stringify(EMPTY)));
    const start = JSON.stringify({
      type: 'message.started', sessionId: 'replay-owner', seq: 1, at: '', messageId: 'one', role: 'assistant',
    });
    const words = JSON.stringify({
      type: 'text.delta', sessionId: 'replay-owner', seq: 2, at: '', messageId: 'one', text: 'once',
    });

    act(() => {
      listener!.event(start);
      listener!.event(words);
      listener!.event(start);
      listener!.event(words);
    });

    expect(result.current.items).toHaveLength(1);
    expect(result.current.items[0]?.kind === 'message' && result.current.items[0].text).toBe('once');
  });
});

it('reports catch-up until a cached transcript is confirmed', () => {
  const first = renderHook(() => useSession('refresh-status'));
  act(() => listener!.snapshot(JSON.stringify(opened)));
  first.unmount();
  const next = renderHook(() => useSession('refresh-status'));
  expect(next.result.current.items[0]?.id).toBe('m1');
  expect(next.result.current).toMatchObject({ catchingUp: true });
  act(() => listener!.snapshot(JSON.stringify(opened)));
  expect(next.result.current).toMatchObject({ catchingUp: false });
});

it('shows a contiguous background update before the next snapshot', () => {
  renderHook(useLiveSessions);
  const first = renderHook(() => useSession('recent-chat'));
  act(() => listener!.snapshot(JSON.stringify(opened)));
  first.unmount();
  act(() => sidebarEvent({
    type: 'message.started', sessionId: 'recent-chat', seq: 4, at: '', messageId: 'm2', role: 'assistant',
  }));
  const next = renderHook(() => useSession('recent-chat'));
  expect(next.result.current.items.map(item => item.id)).toEqual(['m1', 'm2']);
});
