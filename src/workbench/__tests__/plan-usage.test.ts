/**
 * What the usage of a plan reads as: the chip, its tooltip and the sentences of
 * the panel. Which limits an account has, and how close each one is, is the
 * server's to say (server/src/provider_cli/usage.rs).
 */
import { describe, expect, it } from 'vitest';

import {
  chipReads,
  chipWindows,
  clearsReads,
  clockReads,
  moneyReads,
  percentReads,
  type PlanWindow,
  untilReads,
  windowReads,
} from '@/workbench/plan-usage';

const SESSION: PlanWindow = {
  key: 'session',
  label: 'This session',
  chip: '5h',
  spanSeconds: 18_000,
  percent: 74,
  resetsAt: '2026-08-20T14:50:00Z',
  severity: 'normal',
};
const WEEK: PlanWindow = {
  key: 'week',
  label: 'This week',
  chip: 'wk',
  spanSeconds: 604_800,
  percent: 18,
  resetsAt: '2026-08-23T07:00:00Z',
  severity: 'normal',
};
const ONE_MODEL: PlanWindow = { ...WEEK, key: 'model:small', label: 'This week · Small', chip: null };

describe('what the chip says', () => {
  const now = new Date('2026-08-20T08:00:00.000Z');

  it('names every figure, because two bare percentages say which is which to nobody', () => {
    // They are on the top line side by side (bw-malh.5), so each has to say
    // which window it is measuring without being hovered.
    expect(chipReads(SESSION, 'UTC')).toBe('5h 74% · resets 14:50');
    expect(chipReads(WEEK, 'UTC')).toBe('wk 18%');
  });

  it('gives only a window of a day or less its reset time', () => {
    expect(chipReads({ ...SESSION, spanSeconds: 86_400 }, 'UTC')).toBe('5h 74% · resets 14:50');
    expect(chipReads({ ...SESSION, spanSeconds: 86_401 }, 'UTC')).toBe('5h 74%');
    // A window whose length nobody stated may be a month.
    expect(chipReads({ ...SESSION, spanSeconds: null }, 'UTC')).toBe('5h 74%');
  });

  it('says only the percentage when nothing resets on a clock', () => {
    expect(chipReads({ ...SESSION, resetsAt: null })).toBe('5h 74%');
    expect(chipReads({ ...WEEK, percent: null, resetsAt: null })).toBe('wk —');
  });

  it('uses the full name of a window with no short one', () => {
    expect(chipReads(ONE_MODEL, 'UTC')).toBe('This week · Small 18%');
  });

  it('rounds rather than showing a percentage to four places', () => {
    expect(percentReads(73.6)).toBe('74%');
    expect(percentReads(null)).toBe('—');
  });

  it('spells the whole thing out for the tooltip', () => {
    expect(
      windowReads({ ...WEEK, percent: 60, resetsAt: '2026-08-20T10:30:00Z' }, now, 'UTC'),
    ).toBe('60% of this window used — resets 10:30 (in 2h 30m)');
    expect(windowReads({ ...WEEK, percent: null, resetsAt: null }, now, 'UTC')).toBe(
      'Usage not reported',
    );
  });

  it('reads a bad time as no time rather than as NaN', () => {
    expect(clockReads('not a date')).toBeNull();
    expect(clockReads(null)).toBeNull();
    expect(untilReads('not a date', now)).toBeNull();
  });
});

describe('which windows are on the top line', () => {
  it('shows those the provider gave a short name, in its order', () => {
    expect(chipWindows([SESSION, ONE_MODEL, WEEK])).toEqual([SESSION, WEEK]);
  });

  it('shows the one closest to its limit when none has a short name', () => {
    // The chip is the only way into the panel, so it is never left out.
    const quiet = { ...ONE_MODEL, key: 'quiet', percent: null };
    const fuller = { ...ONE_MODEL, key: 'fuller', percent: 40 };
    expect(chipWindows([quiet, ONE_MODEL, fuller])).toEqual([fuller]);
    expect(chipWindows([quiet])).toEqual([quiet]);
    expect(chipWindows([])).toEqual([]);
  });
});

describe('which limits a reset resets', () => {
  it('names them as the provider does', () => {
    expect(clearsReads(['session', 'week'], [SESSION, WEEK])).toBe('limits for this session and this week');
    expect(clearsReads(['week'], [SESSION, WEEK])).toBe('limit for this week');
  });

  it('says usage limits when the provider does not say which, or names one it never listed', () => {
    expect(clearsReads([], [SESSION, WEEK])).toBe('usage limits');
    expect(clearsReads(['month'], [SESSION, WEEK])).toBe('usage limits');
  });
});

describe('money past the plan', () => {
  it('reads as money, or as a plain number with no known currency', () => {
    expect(moneyReads(24.33, 'USD')).toBe('$24.33');
    expect(moneyReads(100, 'USD')).toBe('$100.00');
    expect(moneyReads(5, null)).toBe('5.00');
  });
});

describe('how long until it comes back', () => {
  const now = new Date('2026-08-20T08:00:00.000Z');

  it('counts down in the units a reader thinks in', () => {
    expect(untilReads('2026-08-20T08:09:00Z', now)).toBe('9m');
    expect(untilReads('2026-08-20T10:14:00Z', now)).toBe('2h 14m');
    expect(untilReads('2026-08-20T11:00:00Z', now)).toBe('3h');
    expect(untilReads('2026-08-23T11:00:00Z', now)).toBe('3d 3h');
    expect(untilReads('2026-08-23T08:00:00Z', now)).toBe('3d');
  });

  it('never says 0m or "in soon": under a minute reads as "in under a minute"', () => {
    expect(untilReads('2026-08-20T08:00:30Z', now)).toBe('under a minute');
    expect(untilReads('2026-08-20T07:00:00Z', now)).toBe('under a minute');
  });
});
