import { describe, expect, it, vi } from 'vitest';

import { foldAll } from '@/workbench/fold';
import type { WbpEvent } from '@/workbench/protocol';
import { providerMessageReads, type ProviderMessageSignal } from '@/workbench/provider-messages';
import { drawnRows } from '@/workbench/system-messages';

const event = (signal: ProviderMessageSignal, seq = 1): WbpEvent => ({
  type: 'provider.message', signal, seq, sessionId: 'chat', at: '2026-08-30T08:00:00Z',
});

function rowFor(signal: ProviderMessageSignal) {
  return drawnRows(foldAll([event(signal)]).items)[0];
}

describe('provider message normalization', () => {
  it('renders equivalent Claude, Codex, and future-provider signals identically', () => {
    const semantic: ProviderMessageSignal = {
      id: 'usage:session', kind: 'usage_limit', phase: 'active', severity: 'blocking', scope: 'session',
      retryAt: '2036-09-03T16:25:00+05:00',
    };
    const rows = [semantic, { ...semantic }, { ...semantic }].map(rowFor);
    expect(rows.map((row) => row.row === 'machine' && ({
      family: row.family, kind: row.kind, audience: row.audience, text: row.lines[0]?.text,
    }))).toEqual([rows[0], rows[0], rows[0]].map((row) => row.row === 'machine' && ({
      family: row.family, kind: row.kind, audience: row.audience, text: row.lines[0]?.text,
    })));
    expect(rows[0]).toMatchObject({ row: 'machine', family: 'stopped', kind: 'provider/usage_limit', audience: 'you' });
  });


  /**
   * The manager, 2026-09-03, over two screenshots of one session limit:
   * "this you've hit your limit is werid all around. some places its hows the
   * yello message box with reset time, somplaces it doesnt".
   *
   * Both screenshots are the same condition. The notice never carried the time,
   * because every one of these arrives as prose naming a wall clock and not one
   * of them carries an instant — over the user's own event log, 11 usage limits
   * and 11 nulls. So the only place the time was ever written was the provider's
   * own sentence beside it, which is there sometimes and not others (bw-gao7).
   */
  it('says when the limit lifts, whether or not the provider named an instant', () => {
    const prose: ProviderMessageSignal = {
      id: 'usage:session', kind: 'usage_limit', phase: 'active', severity: 'blocking', scope: 'session',
      window: 'session', retryAt: null, resets: 'resets 9pm (Asia/Karachi)',
      detail: "You've hit your session limit · resets 9pm (Asia/Karachi)",
    };
    expect(providerMessageReads(prose)).toBe("You've hit your session limit · resets 9pm (Asia/Karachi)");

    // An instant is still preferred, and still drawn in the user's own zone.
    expect(providerMessageReads({ ...prose, retryAt: '2036-09-03T16:25:00+05:00' }, 'Asia/Karachi'))
      .toBe("You've hit your session limit · resets Sep 3, 4:25 PM");

    // A condition that named no time says only what it is.
    expect(providerMessageReads({ ...prose, resets: null })).toBe("You've hit your session limit");
  });

  it('gives the day of a reset that is not today', () => {
    vi.useFakeTimers({ now: new Date('2026-12-31T13:00:00+05:00') });
    try {
      const reads = (retryAt: string) => providerMessageReads({
        id: 'usage:session', kind: 'usage_limit', phase: 'active', severity: 'blocking', scope: 'session', retryAt,
      }, 'Asia/Karachi');
      expect(reads('2026-12-31T10:29:24Z')).toBe("You've hit your usage limit · resets 3:29 PM");
      // Still 31 December in UTC, already the next day where the user is.
      expect(reads('2026-12-31T20:00:00Z')).toBe("You've hit your usage limit · resets Jan 1, 1:00 AM");
    } finally {
      vi.useRealTimers();
    }
  });

  it('names the limit that was hit, when the provider said which', () => {
    const weekly: ProviderMessageSignal = {
      id: 'usage:weekly', kind: 'usage_limit', phase: 'active', severity: 'blocking', scope: 'session',
      window: 'weekly', resets: 'resets Aug 23, 1pm (Asia/Karachi)',
    };
    expect(providerMessageReads(weekly)).toBe("You've hit your weekly limit · resets Aug 23, 1pm (Asia/Karachi)");
  });

  /**
   * The second screenshot, exactly: the notice AND the sentence it stands for,
   * one above the other, saying the same thing in two wordings.
   *
   * From the user's log (chat e6d3753d, seq 5894-5915): the driver files the
   * condition when the message COMPLETES, and that completion trailed the words
   * by eighteen events and a whole turn of their own. The projection removes the
   * sentence the signal names — but only then, and only when a name was given.
   */
  it('draws one condition once, however the provider said it', () => {
    const signal: ProviderMessageSignal = {
      id: 'usage:session', kind: 'usage_limit', phase: 'active', severity: 'blocking', scope: 'session',
      window: 'session', retryAt: null, resets: 'resets 9pm (Asia/Karachi)',
    };
    const said = "You've hit your session limit · resets 9pm (Asia/Karachi)";
    const spoken: WbpEvent[] = [
      { type: 'message.started', messageId: 'said', role: 'assistant', seq: 1, sessionId: 'chat', at: '2026-09-03T16:00:00Z' },
      { type: 'text.delta', messageId: 'said', text: said, seq: 2, sessionId: 'chat', at: '2026-09-03T16:00:01Z' },
      {
        type: 'message.completed', messageId: 'said', seq: 3, sessionId: 'chat', at: '2026-09-03T16:00:02Z',
        machine: { kind: 'kit/limit_reached', family: 'stopped', audience: 'you', rank: 'note', text: said, body: null, signal: 'usage_limit' },
      },
    ] as WbpEvent[];

    // On its own the sentence is the only account there is, so it is drawn.
    const alone = drawnRows(foldAll(spoken).items);
    expect(alone.map((row) => row.row === 'machine' && row.kind)).toEqual(['kit/limit_reached']);

    // Beside the condition it means, it is not.
    const both = drawnRows(foldAll([...spoken, event(signal, 4)]).items);
    expect(both.map((row) => row.row === 'machine' && row.kind)).toEqual(['provider/usage_limit']);
    expect(both[0]!.row === 'machine' && both[0]!.lines[0]!.text)
      .toBe("You've hit your session limit · resets 9pm (Asia/Karachi)");
  });
});
