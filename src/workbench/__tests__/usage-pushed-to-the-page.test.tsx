/**
 * The plan chips on a chat nobody is typing in.
 *
 * The complaint: the figures at the top of a chat only moved when THAT chat
 * moved, so a conversation left sitting while another one spent showed a number
 * from minutes ago (bw-dmoe).
 *
 * The figure is the account's, so no screen reads it: the sidecar keeps it
 * fresh and says it down the stream every page already holds. What is checked
 * here is that the chat draws what arrives without ever asking, and that two
 * screens open at once are looking at one number rather than two.
 */
import { act, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { PlanUsage } from '@/workbench/plan-usage';

import { tagged } from './tagged';

/** Every stream opened during a case, newest last. */
let opened: FakeStream[] = [];

/** The browser's WebSocket, as much of it as the live store touches. */
class FakeStream {
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;

  constructor(readonly url: string) {
    opened.push(this);
  }

  close(): void {
    this.closed = true;
  }


  /** The sidecar says what one account has spent. */
  saysUsage(percent: number, profile?: string): void {
    this.onmessage?.(
      tagged(
        'workbench',
        JSON.stringify({ kind: 'usage', provider: 'claude', ...(profile ? { profile } : {}), usage: reading(percent) }),
      ),
    );
  }

  /** The connection dies. */
  drops(): void {
    this.onerror?.();
  }
}

function reading(percent: number): PlanUsage {
  return {
    available: true,
    plan: 'max',
    windows: [
      {
        key: 'session',
        label: 'This session',
        chip: '5h',
        spanSeconds: 18_000,
        percent,
        resetsAt: '2026-08-20T22:20:00Z',
        severity: 'normal',
      },
      { key: 'week', label: 'This week', chip: 'wk', spanSeconds: 604_800, percent: 70, resetsAt: null, severity: 'normal' },
    ],
    credits: null,
    balances: [],
    driving: [],
    resets: null,
    at: '2026-08-20T18:00:00Z',
  };
}

/** How much of the session is spent, or undefined when nobody has said. */
const spent = (usage: PlanUsage) => usage.windows.find((w) => w.key === 'session')?.percent;

async function freshModule() {
  vi.resetModules();
  return await import('@/workbench/live');
}

beforeEach(() => {
  opened = [];
  vi.stubGlobal('WebSocket', FakeStream);
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.reject(new Error('the screen asked for the plan figure itself'))),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the plan figure on a silent chat', () => {
  it('arrives on the stream, and is never asked for', async () => {
    const { usePlanUsage } = await freshModule();
    const { result } = renderHook(() => usePlanUsage('claude'));

    expect(result.current.available, 'a figure was claimed before the sidecar said one').toBe(false);
    expect(globalThis.fetch, 'the screen went and asked for it').not.toHaveBeenCalled();

    act(() => opened[0].saysUsage(47));
    expect(spent(result.current)).toBe(47);

    // The account spends in another chat entirely; this one is not touched and
    // still moves.
    act(() => opened[0].saysUsage(52));
    expect(spent(result.current)).toBe(52);
    expect(globalThis.fetch).not.toHaveBeenCalled();
  });

  it('keeps each account\'s figure apart, and both of them fresh', async () => {
    // A usage limit belongs to a login. One figure per provider meant the work
    // account's reading landed on the personal account's chat and back again
    // every thirty seconds, each overwriting the other (bw-5ihw.8).
    const { usePlanUsage } = await freshModule();
    const mine = renderHook(() => usePlanUsage('claude'));
    const work = renderHook(() => usePlanUsage('claude', 'work'));

    act(() => opened[0].saysUsage(47));
    expect(spent(mine.result.current)).toBe(47);
    expect(work.result.current.available, "the work account took the system account's figure").toBe(false);

    act(() => opened[0].saysUsage(91, 'work'));
    expect(spent(work.result.current)).toBe(91);
    expect(spent(mine.result.current), 'the system account lost its own figure').toBe(47);
  });

  it('is one number for every screen on it, over one connection', async () => {
    const { usePlanUsage } = await freshModule();
    const first = renderHook(() => usePlanUsage('claude'));
    const second = renderHook(() => usePlanUsage('claude'));

    expect(opened.length, 'each screen opened its own stream').toBe(1);
    act(() => opened[0].saysUsage(61));
    expect(spent(first.result.current)).toBe(61);
    expect(spent(second.result.current)).toBe(61);
  });

  it('clears the figure when the stream drops, rather than retaining it', async () => {
    const { usePlanUsage } = await freshModule();
    const { result } = renderHook(() => usePlanUsage('claude'));

    act(() => opened[0].saysUsage(47));
    expect(spent(result.current)).toBe(47);

    // The connection dies. Everything else on screen that came down it is let
    // go here, because a memory drawn as an answer is worse than no answer —
    // and the figure is the worst of them for it, since a number reads exactly
    // the same whether it was fetched a moment ago or an hour ago. It was the
    // one thing the drop left alone, so the chip sat on a dead reading until
    // somebody reloaded the page (bw-643q.1).
    act(() => opened[0].drops());
    expect(result.current.available, 'the chip kept a number nobody was still being told').toBe(false);
    expect(result.current.windows).toEqual([]);
  });

  it('lets the figure go when it stops arriving, with the connection still open', async () => {
    vi.useFakeTimers();
    try {
      const { usePlanUsage } = await freshModule();
      const { result } = renderHook(() => usePlanUsage('claude'));

      act(() => opened[0].saysUsage(47));
      expect(spent(result.current)).toBe(47);

      // The sidecar goes on saying it. A figure that has not moved is still an
      // answer, so it stands.
      act(() => {
        vi.advanceTimersByTime(30_000);
        opened[0].saysUsage(47);
      });
      act(() => {
        vi.advanceTimersByTime(30_000);
        opened[0].saysUsage(47);
      });
      expect(spent(result.current), 'a figure still being said was thrown away').toBe(47);

      // Now it goes quiet, and the socket does NOT close: the sidecar is its own
      // process behind the app's server, which retries it without telling the
      // page. Waiting on a close meant the chip could sit on a dead reading for
      // as long as the app stayed up (bw-643q.4).
      act(() => {
        vi.advanceTimersByTime(90_000);
      });
      expect(result.current.available, 'the chip kept a figure nobody had said for three beats').toBe(false);
      expect(result.current.windows).toEqual([]);
      expect(opened[0].closed, 'the case proved nothing: the connection had gone too').toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it('draws the figure the stream said on the chip itself', async () => {
    const { usePlanUsage } = await freshModule();
    const { PlanChip } = await import('@/workbench/usage-view');

    function Chip() {
      return <PlanChip usage={usePlanUsage('claude')} onOpen={() => {}} />;
    }
    render(<Chip />);
    expect(screen.queryByTestId('plan-chip'), 'a chip was drawn before any figure arrived').toBeNull();

    act(() => opened[0].saysUsage(47));
    const chip = screen.getAllByTestId('plan-chip').find((one) => one.dataset.window === 'session')!;
    expect(chip.textContent).toContain('5h 47%');
    expect(chip.getAttribute('data-percent')).toBe('47');
  });
});
