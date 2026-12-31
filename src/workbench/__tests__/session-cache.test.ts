import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { request } from '@/lib/api';
import { EMPTY } from '@/workbench/fold';
import { useLiveSessions } from '@/workbench/live';
import type { WbpEvent } from '@/workbench/protocol';
import { preloadChat, useSession } from '@/workbench/use-session';

let sidebar: { frame(data: string): void };
let listener: { since(): number; current(): void; snapshot(data: string): void; event(data: string): void; error?(data: string): void } | null = null;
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

  it('waits for history on a quick return even after the session has started', () => {
    const { result } = renderHook(() => useSession('already-importing'));
    act(() => listener!.snapshot(JSON.stringify({ ...EMPTY, state: 'dormant', lastSeq: 1, provider: 'test' })));
    expect(result.current.loading).toBe(true);
    act(() => listener!.snapshot(JSON.stringify(opened)));
    expect(result.current.items[0]?.id).toBe('m1');
    expect(result.current.loading).toBe(false);
  });

  it('finishes a genuinely empty history when the server confirms the read', () => {
    const { result } = renderHook(() => useSession('empty-history'));
    act(() => listener!.snapshot(JSON.stringify({ ...EMPTY, state: 'dormant' })));
    expect(result.current.loading).toBe(true);
    act(() => listener!.current());
    expect(result.current.loading).toBe(false);
    expect(result.current.items).toEqual([]);
  });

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

describe('a background update shown before the chat stream answers', () => {
  const started = (sessionId: string, seq: number, messageId: string): WbpEvent => ({
    type: 'message.started', sessionId, seq, at: '', messageId, role: 'assistant',
  });
  const ids = (view: { items: { id: string }[] }) => view.items.map(item => item.id);

  function leftOpenAt3(id: string) {
    renderHook(useLiveSessions);
    const first = renderHook(() => useSession(id));
    act(() => listener!.snapshot(JSON.stringify(opened)));
    first.unmount();
  }

  it('draws consecutive updates without moving the resume position', () => {
    leftOpenAt3('preview-consecutive');
    act(() => sidebarEvent(started('preview-consecutive', 4, 'm2')));
    const next = renderHook(() => useSession('preview-consecutive'));
    expect(ids(next.result.current)).toEqual(['m1', 'm2']);
    expect(listener!.since()).toBe(3);
  });

  it('stops at a missing update and takes the whole page from the chat stream', () => {
    leftOpenAt3('preview-gap');
    act(() => sidebarEvent(started('preview-gap', 4, 'm2')));
    act(() => sidebarEvent(started('preview-gap', 6, 'm4')));
    act(() => sidebarEvent(started('preview-gap', 7, 'm5')));
    const next = renderHook(() => useSession('preview-gap'));
    expect(ids(next.result.current)).toEqual(['m1', 'm2']);
    expect(listener!.since()).toBe(3);

    const page = ['m1', 'm2', 'm3', 'm4', 'm5'].map(id => ({ ...opened.items[0], id }));
    act(() => listener!.snapshot(JSON.stringify({ ...opened, items: page, lastSeq: 7 })));
    expect(ids(next.result.current)).toEqual(['m1', 'm2', 'm3', 'm4', 'm5']);
    expect(listener!.since()).toBe(7);
  });

  it('drops the preview when the stream says the saved page is current', () => {
    leftOpenAt3('preview-current');
    act(() => sidebarEvent(started('preview-current', 4, 'm2')));
    const next = renderHook(() => useSession('preview-current'));
    act(() => listener!.current());
    expect(ids(next.result.current)).toEqual(['m1']);
    act(() => listener!.event(JSON.stringify(started('preview-current', 4, 'm2'))));
    expect(ids(next.result.current)).toEqual(['m1', 'm2']);
  });

  it('follows a long streamed answer to its end', () => {
    leftOpenAt3('preview-long');
    act(() => {
      sidebarEvent(started('preview-long', 4, 'm2'));
      for (let seq = 5; seq < 1005; seq++) {
        sidebarEvent({ type: 'text.delta', sessionId: 'preview-long', seq, at: '', messageId: 'm2', text: 'a' });
      }
    });
    const next = renderHook(() => useSession('preview-long'));
    expect(next.result.current.items[1]).toMatchObject({ text: 'a'.repeat(1000) });
    expect(listener!.since()).toBe(3);
  });

  it('bounds how many rows it adds', () => {
    leftOpenAt3('preview-bound');
    act(() => { for (let seq = 4; seq < 1004; seq++) sidebarEvent(started('preview-bound', seq, `n${seq}`)); });
    const next = renderHook(() => useSession('preview-bound'));
    expect(next.result.current.items).toHaveLength(201);
  });
});

describe('a chat read ahead of the click', () => {
  const answers = (view: unknown) => vi.mocked(request).mockResolvedValue({ ok: true, json: async () => view } as Response);
  beforeEach(() => { listener = null; vi.mocked(request).mockReset(); });

  it('is drawn at once and still asks the chat stream for its snapshot', async () => {
    answers({ ...opened, hasOlder: true, historyCursor: 1 });
    await preloadChat('ahead-open');
    const chat = renderHook(() => useSession('ahead-open'));
    expect(chat.result.current.loading).toBe(false);
    expect(chat.result.current.catchingUp).toBe(true);
    expect(chat.result.current.items.map((item) => item.id)).toEqual(['m1']);
    expect(chat.result.current.loadOlder).toBeNull();
    expect(listener!.since()).toBe(0);

    act(() => listener!.snapshot(JSON.stringify({ ...opened, items: [...opened.items, { ...opened.items[0], id: 'm2' }], lastSeq: 9 })));
    expect(chat.result.current.items.map((item) => item.id)).toEqual(['m1', 'm2']);
    expect(chat.result.current.catchingUp).toBe(false);
    expect(listener!.since()).toBe(9);
  });

  it('never replaces what the chat stream has said', async () => {
    let answer!: (res: Response) => void;
    vi.mocked(request).mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const reading = preloadChat('ahead-late');
    const chat = renderHook(() => useSession('ahead-late'));
    act(() => listener!.snapshot(JSON.stringify({ ...opened, lastSeq: 7 })));
    await act(async () => { answer({ ok: true, json: async () => ({ ...opened, items: [], lastSeq: 2 }) } as Response); await reading; });
    expect(chat.result.current.items.map((item) => item.id)).toEqual(['m1']);
    expect(listener!.since()).toBe(7);
  });

  it('follows consecutive sidebar events without a resume position', async () => {
    renderHook(useLiveSessions);
    answers(opened);
    await preloadChat('ahead-follow');
    for (const [seq, id] of [[4, 'm2'], [6, 'm3']] as const) {
      act(() => sidebarEvent({ type: 'message.started', sessionId: 'ahead-follow', seq, at: '', messageId: id, role: 'assistant' }));
    }
    const chat = renderHook(() => useSession('ahead-follow'));
    expect(chat.result.current.items.map((item) => item.id)).toEqual(['m1', 'm2']);
    expect(listener!.since()).toBe(0);
  });

  it('reads a chat once, and never one that has been open', async () => {
    answers(opened);
    await Promise.all([preloadChat('ahead-once'), preloadChat('ahead-once')]);
    await preloadChat('ahead-once');
    expect(request).toHaveBeenCalledTimes(1);
    const chat = renderHook(() => useSession('ahead-seen'));
    act(() => listener!.snapshot(JSON.stringify(opened)));
    chat.unmount();
    await preloadChat('ahead-seen');
    expect(request).toHaveBeenCalledTimes(1);
  });

  it('opens as usual when reading ahead fails', async () => {
    vi.mocked(request).mockRejectedValue(new Error('offline'));
    await preloadChat('ahead-failed');
    const chat = renderHook(() => useSession('ahead-failed'));
    expect(chat.result.current.loading).toBe(true);
    expect(listener!.since()).toBe(0);
  });
});
