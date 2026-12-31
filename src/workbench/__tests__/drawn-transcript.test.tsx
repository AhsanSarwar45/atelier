/**
 * The transcript is two independent windows: storage retains every loaded
 * forty-item page, while the DOM contains only what is on screen plus
 * overscan. History moves only when the user moves upward near its head.
 */
import { createRef } from 'react';

import { act, fireEvent, render, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { useStickToBottom, type StickToBottom } from '@/hooks/use-stick-to-bottom';
import { widgetBlock, type ChatWidget } from '@/workbench/chat-widgets';
import { DrawnTranscript, OVERSCAN, SCREENFUL, useUsedControls } from '@/workbench/drawn-transcript';
import type { LookableImage } from '@/workbench/protocol';
import type { DrawnRow } from '@/workbench/system-messages';

const MENTIONS: Mentions = { split: (text) => [{ kind: 'text', text }] };
const LOOK = (_image: LookableImage) => {};
const NOWHERE = () => {};
const STAND = () => NOWHERE;

function rows(many: number, prefix = 'm'): DrawnRow[] {
  return Array.from({ length: many }, (_, index) => ({
    row: 'other' as const,
    item: {
      kind: 'message' as const,
      id: `${prefix}-${index}`,
      role: index % 2 ? 'assistant' as const : 'user' as const,
      text: `message ${index}`,
      images: [],
      done: true,
      parentId: null,
    },
  }));
}

function chat(given: {
  rows?: DrawnRow[];
  loadedItems?: number;
  sessionId?: string;
  stick?: StickToBottom;
  target?: string;
  onOlder?: (() => Promise<{ added: number; hasOlder: boolean }>) | null;
} = {}) {
  const pane = createRef<HTMLDivElement>();
  const used = new Set<string>();
  let currentRows = given.rows ?? rows(400);
  let currentLoaded = given.loadedItems ?? currentRows.length;
  let currentSession = given.sessionId ?? 's';
  const show = () => (
    <div ref={pane} data-testid="pane">
      <DrawnTranscript
        rows={currentRows}
        loadedItems={currentLoaded}
        sessionId={currentSession}
        mentions={MENTIONS}
        onLook={LOOK}
        pane={pane}
        onOlder={given.onOlder}
        target={given.target}
        toTheEnd={given.stick?.toTheEnd ?? NOWHERE}
        stand={given.stick?.stand ?? STAND}
        onAdjusted={given.stick?.onAdjusted}
        used={used}
      />
    </div>
  );
  // The production pane exists while the loading shell is visible, before the
  // transcript mounts. Model that ref lifecycle explicitly.
  const drawn = render(<div ref={pane} data-testid="pane" />);
  if (given.stick) {
    const box = pane.current!;
    growsWithTheTranscript(box);
    // A browser clamps the offset when measured content is shorter than estimated.
    let top = 0;
    const clamp = (value: number) => Math.max(0, Math.min(value, box.scrollHeight - box.clientHeight));
    Object.defineProperty(box, 'scrollTop', {
      get: () => clamp(top),
      set: (value: number) => { top = clamp(value); },
    });
    act(() => given.stick!.paneRef(box));
  }
  drawn.rerender(show());
  const again = (next: { rows?: DrawnRow[]; loadedItems?: number; sessionId?: string }) => {
    currentRows = next.rows ?? currentRows;
    currentLoaded = next.loadedItems ?? next.rows?.length ?? currentLoaded;
    currentSession = next.sessionId ?? currentSession;
    drawn.rerender(show());
  };
  return { ...drawn, pane, again };
}

/**
 * Gives the pane the scroll height the browser would give it: the height of the
 * one box inside it, which React writes at the moment it commits the added rows
 * and not a moment before. A height a test moves manually ahead of the render is
 * a height the pane could never have had at that point, and code that reads it
 * before the commit — which is the only place the growth can be measured from —
 * reads the answer to a question nobody had asked yet.
 */
function growsWithTheTranscript(box: HTMLElement): void {
  Object.defineProperty(box, 'scrollHeight', {
    configurable: true,
    get: () => {
      const drawn = box.querySelector('[data-testid="virtual-transcript"]') as HTMLElement | null;
      return drawn ? parseFloat(drawn.style.height || '0') : 0;
    },
  });
}

function scroll(box: HTMLElement, top: number): void {
  box.scrollTop = top;
  box.dispatchEvent(new Event('scroll'));
}

function wheel(box: HTMLElement, deltaY: number): void {
  box.dispatchEvent(new WheelEvent('wheel', { deltaY }));
}

beforeEach(() => {
  // TanStack Virtual reads real element geometry. jsdom has none, so give the
  // scroll pane one ten-row viewport and measured transcript wrappers their
  // estimated height. This exercises the real virtualizer, not a test double.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 52 : 520;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
});

describe('the virtual transcript window', () => {
  it('retains every loaded item while mounting only the viewport and overscan', async () => {
    const { findByTestId } = chat();
    const transcript = await findByTestId('virtual-transcript');
    expect(transcript).toHaveAttribute('data-total-items', '400');
    await waitFor(() => expect(Number(transcript.getAttribute('data-mounted-items'))).toBeGreaterThan(0));
    const mounted = Number(transcript.getAttribute('data-mounted-items'));
    expect(mounted).toBeGreaterThan(0);
    expect(mounted).toBeLessThanOrEqual(10 + OVERSCAN * 2);
    expect(transcript.querySelectorAll('[data-transcript-key]')).toHaveLength(mounted);
  });

  it('asks for exactly one forty-item page on upward travel within one viewport of the head', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const { pane } = chat({ onOlder: older });
    await act(async () => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    expect(older).toHaveBeenCalledTimes(1);
  });

  it('does not fetch history to restore a saved position outside the latest page', async () => {
    const sessionId = 'replaced-page';
    const first = chat({ sessionId, rows: rows(80, 'old') });
    growsWithTheTranscript(first.pane.current!);
    await act(async () => scroll(first.pane.current!, 200));
    first.unmount();

    const older = vi.fn().mockResolvedValue({ added: 0, hasOlder: false });
    const reopened = chat({ sessionId, rows: rows(40, 'new'), onOlder: older });
    await act(async () => {});
    expect(older).not.toHaveBeenCalled();
    await act(async () => wheel(reopened.pane.current!, -120));
    expect(older).toHaveBeenCalledTimes(1);
  });

  it('asks for older history when upward wheel intent cannot move a pane already at its top', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const { pane } = chat({ rows: rows(4), onOlder: older });
    await act(async () => {
      wheel(pane.current!, -120);
      wheel(pane.current!, -120);
    });
    expect(pane.current!.scrollTop).toBe(0);
    expect(older).toHaveBeenCalledTimes(1);
  });

  it('does not treat a downward wheel at the top as a request for older history', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const { pane } = chat({ rows: rows(4), onOlder: older });
    await act(async () => wheel(pane.current!, 120));
    expect(older).not.toHaveBeenCalled();
  });

  it('can load again after older parents make the drawn projection smaller', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const { pane, again } = chat({ rows: rows(80), onOlder: older });
    await act(async () => wheel(pane.current!, -120));
    await act(async () => again({ rows: rows(10, 'refolded') }));
    await act(async () => new Promise((resolve) => setTimeout(resolve, 60)));
    await act(async () => wheel(pane.current!, -120));
    expect(older).toHaveBeenCalledTimes(2);
  });

  it('can load again when older parents replace drawn rows one for one', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const sameRows = rows(80);
    const { pane, again } = chat({ rows: sameRows, loadedItems: 80, onOlder: older });
    await act(async () => wheel(pane.current!, -120));
    await act(async () => again({ rows: sameRows, loadedItems: 120 }));
    await act(async () => new Promise((resolve) => setTimeout(resolve, 60)));
    await act(async () => wheel(pane.current!, -120));
    expect(older).toHaveBeenCalledTimes(2);
  });

  it('does not load merely because the chat opened, on downward travel, or far from the head', async () => {
    const older = vi.fn().mockResolvedValue({ added: SCREENFUL, hasOlder: true });
    const { pane } = chat({ onOlder: older });
    await act(async () => {
      scroll(pane.current!, 2_000);
      scroll(pane.current!, 1_000);
    });
    expect(older).not.toHaveBeenCalled();
  });

  it('keeps only one history request in flight', async () => {
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const older = vi.fn(() => new Promise<{ added: number; hasOlder: boolean }>((resolve) => { finish = resolve; }));
    const { pane } = chat({ onOlder: older });
    act(() => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
      scroll(pane.current!, 400);
      scroll(pane.current!, 300);
    });
    expect(older).toHaveBeenCalledTimes(1);
    await act(async () => finish({ added: SCREENFUL, hasOlder: true }));
  });

  /**
   * Scrolling back through a long chat is meant to read as one continuous
   * transcript. Announcing every page turned it into a banner blinking on and
   * off at each flick, which on a phone read as a 'load more' control the
   * reader kept having to get past (bw-ad3r.14).
   */
  it('says nothing at all about a page that arrives quickly', async () => {
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const older = vi.fn(() => new Promise<{ added: number; hasOlder: boolean }>((resolve) => { finish = resolve; }));
    const { pane, queryByTestId } = chat({ onOlder: older });

    act(() => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    expect(older).toHaveBeenCalledTimes(1);
    expect(queryByTestId('older-loading')).toBeNull();

    await act(async () => finish({ added: SCREENFUL, hasOlder: true }));
    await act(async () => { await new Promise((done) => setTimeout(done, 500)); });
    expect(queryByTestId('older-loading')).toBeNull();
  });

  it('drops an older-history loader and ignores its stale completion when the chat changes', async () => {
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const older = vi.fn(() => new Promise<{ added: number; hasOlder: boolean }>((resolve) => { finish = resolve; }));
    const { pane, again, queryByTestId } = chat({ onOlder: older });
    act(() => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    // The notice holds back until the page is slow enough to be worth
    // mentioning, so waiting for it is what proves a load is in flight
    // (bw-ad3r.14).
    expect(queryByTestId('older-loading')).toBeNull();
    await act(async () => { await new Promise((done) => setTimeout(done, 500)); });
    expect(queryByTestId('older-loading')).not.toBeNull();

    act(() => again({ sessionId: 'another', rows: rows(40, 'another') }));
    expect(queryByTestId('older-loading')).toBeNull();

    await act(async () => finish({ added: SCREENFUL, hasOlder: true }));
    expect(queryByTestId('older-loading')).toBeNull();
  });

  it('preserves the visible position when older items are prepended', async () => {
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const older = vi.fn(() => new Promise<{ added: number; hasOlder: boolean }>((resolve) => { finish = resolve; }));
    const initial = rows(80, 'new');
    const { pane, again } = chat({ rows: initial, onOlder: older });
    growsWithTheTranscript(pane.current!);

    act(() => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    const before = pane.current!.scrollHeight;
    await act(async () => {
      again({ rows: [...rows(40, 'old'), ...initial] });
      finish({ added: SCREENFUL, hasOlder: true });
    });

    // Down by exactly what was put above them, which is what leaves the words
    // they were reading where they were.
    expect(pane.current!.scrollTop).toBe(500 + (pane.current!.scrollHeight - before));
  });

  /**
   * The user does not stop scrolling while they wait.
   *
   * A page takes a while to come back, and the wheel goes on turning the whole
   * time. What is put back afterwards has to be measured from where they are by
   * then — measured from where they were when they asked, it throws away every pixel
   * they travelled in between, and that is the jump they see (bw-cdav.1).
   */
  it('keeps the scrolling the user did while the page was on its way', async () => {
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const older = vi.fn(() => new Promise<{ added: number; hasOlder: boolean }>((resolve) => { finish = resolve; }));
    const initial = rows(80, 'new');
    const { pane, again } = chat({ rows: initial, onOlder: older });
    growsWithTheTranscript(pane.current!);

    act(() => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    // Still travelling: two hundred more pixels of it before the page lands.
    act(() => scroll(pane.current!, 300));
    const before = pane.current!.scrollHeight;
    await act(async () => {
      again({ rows: [...rows(40, 'old'), ...initial] });
      finish({ added: SCREENFUL, hasOlder: true });
    });

    // From 300, where they had got to — not from the 500 they were at when they asked.
    expect(pane.current!.scrollTop).toBe(300 + (pane.current!.scrollHeight - before));
  });

  it('returns to a saved row that is still loaded', () => {
    const sessionId = 'same-page';
    const initial = rows(40);
    const first = chat({ sessionId, rows: initial });
    growsWithTheTranscript(first.pane.current!);
    act(() => scroll(first.pane.current!, 300));
    const before = rowOffset(first.pane.current!, 'm-6');
    first.unmount();

    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    const next = chat({ sessionId, rows: initial, stick: result.current });
    act(() => scroll(next.pane.current!, next.pane.current!.scrollTop));
    expect(rowOffset(next.pane.current!, 'm-6')).toBe(before);
  });

  it('opens at the latest message when catch-up replaces the saved row', () => {
    const sessionId = 'no-overlap';
    const first = chat({ sessionId, rows: rows(40, 'old') });
    growsWithTheTranscript(first.pane.current!);
    act(() => scroll(first.pane.current!, 300));
    first.unmount();

    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    const next = chat({ sessionId, rows: rows(40, 'recent'), stick: result.current });
    const box = next.pane.current!;
    expect(box.scrollTop).toBeGreaterThan(0);
    expect(box.scrollTop).toBe(box.scrollHeight - box.clientHeight);
  });

  it('positions a linked message in view on explicit navigation', async () => {
    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    const { pane } = chat({ sessionId: 'linked', rows: rows(40), target: 'm-10', stick: result.current });
    const box = pane.current!;
    act(() => scroll(box, box.scrollTop));
    await waitFor(() => expect(rowOffset(box, 'm-10')).toBe(Math.round(box.clientHeight / 3)));
  });

  it.each(['command output', 'diff', 'chart table', 'explainer'])('preserves the open %s when history loads', async (kind) => {
    const initial = rows(SCREENFUL);
    const widget: ChatWidget = kind === 'explainer' ? {
      type: 'explainer', nodes: [{ id: 'a', label: 'Client' }, { id: 'b', label: 'Server' }],
      edges: [{ from: 'a', to: 'b' }],
      steps: [{ label: 'Send', active: ['a'] }, { label: 'Receive', active: ['b'] }],
    } : {
      type: 'chart', chart: 'bar', series: [{ name: 'Time' }], data: [{ label: 'Build', values: [10] }],
    };
    initial[8] = { row: 'other', item: kind === 'chart table' || kind === 'explainer' ? {
      kind: 'message', id: 'result', parentId: null, role: 'assistant', images: [], done: true,
      text: widgetBlock(widget)!, widgets: [widget],
    } : {
      kind: 'tool', id: 'result', title: 'Run tests', name: 'Test', status: 'ok', seconds: 1, summary: null,
      parentId: null, input: {}, output: 'All tests passed.',
      diff: kind === 'diff' ? { path: 'index.ts', before: '', after: 'const a = 1;\n'.repeat(75) } : null,
    } };
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    const view = chat({
      sessionId: 'reading-' + kind, rows: initial, stick: result.current,
      onOlder: () => new Promise(resolve => { finish = resolve; }),
    });
    const box = view.pane.current!;
    act(() => scroll(box, 700));
    act(() => scroll(box, 350));
    const control = () => {
      if (kind === 'chart table') return view.getByText('View data');
      if (kind === 'explainer') return view.getByLabelText('Step 2: Receive');
      return view.getByTestId(kind === 'diff' ? 'diff-expand' : 'tool-toggle');
    };
    const open = () => {
      if (kind === 'chart table') return Boolean(box.querySelector('table'));
      if (kind === 'explainer') return control().getAttribute('aria-current') === 'step';
      if (kind === 'diff') return control().getAttribute('aria-expanded') === 'true';
      return Boolean(view.queryByTestId('tool-output'));
    };
    fireEvent.click(control());
    expect(open()).toBe(true);
    await act(async () => {
      view.again({ rows: [...rows(SCREENFUL, 'older'), ...initial] });
      finish({ added: SCREENFUL, hasOlder: true });
    });
    act(() => scroll(box, box.scrollTop));
    expect(open(), 'history reset the open ' + kind).toBe(true);
  });

  it.each([390, 1440])('keeps the visible row mounted on the first frame of a delayed prepend at %i px', async (width) => {
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(width);
    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const initial = rows(SCREENFUL, 'current');
    const { pane, again } = chat({
      rows: initial,
      sessionId: `touch-prepend-${width}`,
      onOlder: () => new Promise((resolve) => { finish = resolve; }),
      stick: result.current,
    });
    const box = pane.current!;
    act(() => scroll(box, 650));
    act(() => {
      box.dispatchEvent(new Event('touchstart'));
      box.dispatchEvent(new Event('touchmove'));
      scroll(box, 400);
      box.dispatchEvent(new Event('touchend'));
    });
    const before = rowOffset(box, 'current-8');
    expect(before).toBeGreaterThanOrEqual(0);
    expect(before).toBeLessThan(box.clientHeight);
    await act(async () => {
      again({ rows: [...rows(SCREENFUL, 'older'), ...initial] });
      finish({ added: SCREENFUL, hasOlder: true });
    });
    // Chrome can paint before delivering the scroll event for the new offset.
    expect(rowOffset(box, 'current-8')).toBe(before);
    act(() => scroll(box, box.scrollTop));
    expect(rowOffset(box, 'current-8')).toBe(before);
  });

  it.each(['before', 'with', 'after'])('keeps a visible row fixed when a reply arrives %s the older page', async (timing) => {
    const ref = createRef<HTMLElement>();
    const { result } = renderHook(() => useStickToBottom(ref));
    let finish!: (page: { added: number; hasOlder: boolean }) => void;
    const initial = rows(80, 'new');
    const { pane, again } = chat({
      rows: initial,
      sessionId: `reply-${timing}`,
      onOlder: () => new Promise((resolve) => { finish = resolve; }),
      stick: result.current,
    });
    const box = pane.current!;

    act(() => scroll(box, 900));
    act(() => scroll(box, 500));
    act(() => scroll(box, 300));
    act(() => scroll(box, 368));
    const live = rows(1, 'live');
    const older = rows(SCREENFUL, 'old');
    const reading = () => rowOffset(box, 'new-8');
    const before = reading();
    expect(before).toBeGreaterThanOrEqual(0);
    expect(before).toBeLessThan(box.clientHeight);
    if (timing === 'before') {
      again({ rows: [...initial, ...live] });
      expect(reading()).toBe(before);
    }
    await act(async () => {
      again({ rows: [...older, ...initial, ...(timing === 'after' ? [] : live)] });
      finish({ added: SCREENFUL, hasOlder: true });
    });
    // Notify the virtualizer after the browser applies the scroll adjustment.
    act(() => scroll(box, box.scrollTop));
    expect(reading(), 'history displaced the visible row').toBe(before);
    if (timing === 'after') {
      again({ rows: [...older, ...initial, ...live] });
      expect(reading()).toBe(before);
    }
  });

  it('does not apply an exhausted-page anchor to a later live item', async () => {
    const older = vi.fn().mockResolvedValue({ added: 0, hasOlder: false });
    const initial = rows(80);
    const { pane, again } = chat({ rows: initial, onOlder: older });
    let height = initial.length * 52;
    Object.defineProperty(pane.current!, 'scrollHeight', { configurable: true, get: () => height });
    await act(async () => {
      scroll(pane.current!, 900);
      scroll(pane.current!, 500);
    });
    height += 52;
    again({ rows: [...initial, ...rows(1, 'live')] });
    expect(pane.current!.scrollTop).toBe(500);
  });

  it('keeps the next visible row when an older page absorbs the top row', async () => {
    const initial = rows(40, 'reply');
    const earlier = rows(40, 'older');
    const older = async () => ({ added: SCREENFUL, hasOlder: true });
    const { pane, again } = chat({ sessionId: 'absorbed', rows: initial, onOlder: older });
    const box = pane.current!;
    growsWithTheTranscript(box);
    act(() => scroll(box, 600));
    act(() => scroll(box, 12));
    const offset = rowOffset(box, 'reply-1');
    const control = box.querySelector('[data-transcript-key="message:reply-1"]');
    // A previously orphaned item can disappear when its parent loads.
    await act(async () => again({ rows: [...earlier, ...initial.slice(1)], loadedItems: 80 }));
    expect(rowOffset(box, 'reply-1')).toBe(offset);
    expect(box.querySelector('[data-transcript-key="message:reply-1"]')).toBe(control);
  });

  it('keeps a notice group open when older notices join its first line', async () => {
    const group = (...ids: string[]): DrawnRow => ({
      row: 'machine', id: ids[0]!, rank: 'note', family: 'waiting', kind: 'retry',
      audience: 'you', current: false,
      lines: ids.map(id => ({ linkId: 'note:' + id, text: 'Retrying', body: 'Retry ' + id })),
    });
    const newer = rows(39, 'reply');
    const view = chat({ sessionId: 'merged', rows: [group('2'), ...newer] });
    const box = view.pane.current!;
    growsWithTheTranscript(box);
    fireEvent.click(view.getByTestId('note-toggle'));
    expect(view.getByTestId('note-row')).toHaveAttribute('data-open', 'true');
    await act(async () => view.again({ rows: [...rows(39, 'earlier'), group('1', '2'), ...newer] }));
    expect(view.getByTestId('note-row')).toHaveAttribute('data-open', 'true');
    expect(view.getAllByTestId('note-body')).toHaveLength(2);
  });
});

function rowOffset(box: HTMLElement, id: string) {
  const row = box.querySelector<HTMLElement>(`[data-transcript-key="message:${id}"]`);
  expect(row, `reading row ${id} disappeared`).not.toBeNull();
  return Number(row!.dataset.start) - box.scrollTop;
}

describe('transcript row resizing', () => {
  afterEach(() => { vi.unstubAllGlobals(); });

  function resizingChat(sessionId: string) {
    // Deliver late layout changes to the same observers Chrome would notify.
    const observers = new Map<Element, LayoutObserver>();
    class LayoutObserver {
      constructor(readonly callback: ResizeObserverCallback) {}
      observe(node: Element) { observers.set(node, this); }
      unobserve(node: Element) { observers.delete(node); }
      disconnect() { observers.clear(); }
    }
    vi.stubGlobal('ResizeObserver', LayoutObserver);
    const { pane } = chat({ rows: rows(80), sessionId });
    const box = pane.current!;
    growsWithTheTranscript(box);
    Object.assign(box, { scrollTo: ({ top }: ScrollToOptions) => { box.scrollTop = top ?? 0; } });
    const resize = (index: number, height: number) => {
      const target = box.querySelector<HTMLElement>(`[data-index="${index}"]`)!;
      const observer = observers.get(target)!;
      const size = [{ blockSize: height, inlineSize: 1000 }];
      const entry: ResizeObserverEntry = {
        target,
        borderBoxSize: size,
        contentBoxSize: size,
        devicePixelContentBoxSize: size,
        contentRect: new DOMRect(0, 0, 1000, height),
      };
      act(() => observer.callback([entry], observer));
    };
    return { box, resize };
  }

  it.each([140, 32])('holds the text during upward travel when a row above resizes to %i px', (height) => {
    const { box, resize } = resizingChat(`above-${height}`);
    act(() => scroll(box, 410));
    act(() => scroll(box, 300));
    const before = rowOffset(box, 'm-7');
    expect(before).toBeGreaterThan(0);
    resize(1, height);
    expect(rowOffset(box, 'm-7'), 'late resize shifted visible text').toBe(before);
  });

  it('keeps the visible part of a tall reply steady when its last line grows', () => {
    const { box, resize } = resizingChat('tall');
    resize(3, 900);
    act(() => scroll(box, 250));
    const before = rowOffset(box, 'm-3');
    expect(before).toBeLessThan(0);
    resize(3, 1050);
    expect(rowOffset(box, 'm-3')).toBe(before);
  });

  it('leaves the text alone when a row below the viewport grows', () => {
    const { box, resize } = resizingChat('below');
    act(() => scroll(box, 410));
    act(() => scroll(box, 300));
    const before = rowOffset(box, 'm-7');
    resize(16, 240);
    expect(rowOffset(box, 'm-7')).toBe(before);
  });
});

describe('the controls of the open chat', () => {
  it('are drawn anew from each snapshot until the user has used one, and in the next chat', () => {
    const { result, rerender } = renderHook(({ chat, seq }: { chat: string; seq: number }) => useUsedControls(chat, seq), { initialProps: { chat: 'a', seq: 1 } });
    rerender({ chat: 'a', seq: 5 });
    expect(result.current.snapshot).toBe(5);
    result.current.used.add('message:m-1');
    // The agent reconnects.
    rerender({ chat: 'a', seq: 9 });
    expect(result.current).toEqual({ used: new Set(['message:m-1']), snapshot: 5, sessionId: 'a' });
    rerender({ chat: 'b', seq: 2 });
    expect(result.current).toEqual({ used: new Set(), snapshot: 2, sessionId: 'b' });
  });
});
