/**
 * The bar a compacting chat draws (bw-jaoz.14.5).
 *
 * The manager's photograph again: a chat two minutes into compacting itself,
 * drawing a stale command card and a clock counting up, with nothing on the
 * screen saying how much of it was left. Compacting is the only state whose
 * length we can predict — 453 runs recorded on this machine — so it is the only
 * state that gets a bar, and the bar must be honest about the half of runs that
 * are longer than the middle one.
 *
 * Both halves are pinned: the arithmetic, and the bar the arithmetic draws,
 * because "drawn" and "not drawn" are facts about the screen.
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { chatState } from '@/workbench/chat-state';
import type { Doing } from '@/workbench/chat-state';
import {
  SUMMARY_FILL_CAP,
  SUMMARY_RUNS_ENOUGH,
  SUMMARY_TYPICAL_MS,
  ownSummaryMedian,
  summaryFill,
  summaryOverrun,
  typicalSummaryMs,
} from '@/workbench/compaction-progress';
import { WorkingLine } from '@/workbench/transcript-rows';
import { workingLine } from '@/workbench/working-line';

describe('how full the bar is', () => {
  it('starts empty, so the first look says nothing has happened yet', () => {
    expect(summaryFill(0)).toBe(0);
    expect(summaryFill(-1_000), 'a clock read backwards is not progress').toBe(0);
  });

  it('fills against the middle of the runs measured on this machine', () => {
    expect(summaryFill(SUMMARY_TYPICAL_MS / 2)).toBeCloseTo(SUMMARY_FILL_CAP / 2, 5);
  });

  it('arrives at its hold exactly when a typical run would finish', () => {
    expect(summaryFill(SUMMARY_TYPICAL_MS)).toBe(SUMMARY_FILL_CAP);
  });

  it('never claims the last of it, however long the run goes on', () => {
    // Half of all runs are longer than the median. A bar that reached the end
    // and sat there would say finished while the work went on.
    expect(summaryFill(SUMMARY_TYPICAL_MS * 10)).toBe(SUMMARY_FILL_CAP);
    expect(summaryFill(SUMMARY_TYPICAL_MS * 10)).toBeLessThan(1);
    expect(summaryOverrun(SUMMARY_TYPICAL_MS - 1)).toBe(false);
    expect(summaryOverrun(SUMMARY_TYPICAL_MS)).toBe(true);
  });

  it('takes a measured length from a caller that has one', () => {
    // A slower machine, or a longer conversation: same shape, different scale.
    expect(summaryFill(30_000, 60_000)).toBeCloseTo(SUMMARY_FILL_CAP / 2, 5);
    // And an estimate of nothing holds rather than dividing by zero.
    expect(summaryFill(1_000, 0)).toBe(SUMMARY_FILL_CAP);
  });
});

/**
 * The foot of a chat a terminal holds, doing whatever the case says.
 *
 * `typicalMs` is what the sidecar measured in that chat's own project, which is
 * null for a project it has not watched enough of (bw-jaoz.14.9).
 */
function foot(doing: Doing, sinceMs: number, typicalMs: number | null = null) {
  const now = Date.now();
  const read = chatState({
    state: 'dormant',
    externalSession: { id: 'ef56704b', client: 'terminal', doing, since: now - sinceMs, turnSince: null, typicalMs },
  });
  const line = workingLine({
    busy: false,
    label: 'Ready',
    since: null,
    waiting: false,
    thought: 0,
    state: read,
    running: null,
    typicalMs,
  });
  render(<div>{line && <WorkingLine {...line} />}</div>);
  return screen.queryByTestId('compaction-progress-bar');
}

describe('the bar on the screen', () => {
  it('is there from the start of a compacting run, and reads as barely begun', () => {
    const bar = foot('compacting', 2_000);
    expect(bar, 'the one state with nothing else to look at').not.toBeNull();
    expect(Number(bar?.getAttribute('data-fill'))).toBeLessThan(5);
    expect(bar?.getAttribute('data-capped')).toBe('false');
  });

  it('is most of the way across in the middle of one', () => {
    const bar = foot('compacting', SUMMARY_TYPICAL_MS / 2);
    expect(Number(bar?.getAttribute('data-fill'))).toBe(48);
  });

  it('caps at ninety-five past the estimate, and marks itself capped', () => {
    const bar = foot('compacting', SUMMARY_TYPICAL_MS * 3);
    expect(bar?.getAttribute('data-fill')).toBe('95');
    expect(bar?.getAttribute('data-capped'), 'the last of it belongs to the finish').toBe('true');
  });

  it('has been removed the moment the run finishes, because the state it belongs to has', () => {
    // The finish is not the bar reaching the end — it is a different state, and
    // this one takes its bar with it.
    expect(foot('thinking', SUMMARY_TYPICAL_MS), 'a think has no predictable length to fill against').toBeNull();
    expect(foot('idle', 0), 'and a finished chat draws no line at all').toBeNull();
  });

  it('leaves the clock beside the word alone: the bar is the second thing said', () => {
    foot('compacting', 40_000);
    expect(screen.getByTestId('working-line').textContent).toContain('Compacting');
    expect(screen.getByTestId('working-elapsed').textContent).toBe('40s');
  });
});

/**
 * Whose two minutes the bar is filling against (bw-jaoz.14.9).
 *
 * The machine-wide median was measured over every project on this computer at
 * once, which makes it nobody's number in particular: a long conversation in a
 * large repository summarises for longer than a short one, on the same machine,
 * on the same afternoon. A project the app has watched enough of is measured
 * against itself instead — and until then the machine-wide figure stands in,
 * because a bar filling against one recorded run is worse than one filling
 * against 453.
 */
describe("the estimate is this project's own once it has one", () => {
  /** A project's history, as many runs as asked for, all the same length. */
  const runs = (n: number, ms: number) => Array.from({ length: n }, () => ms);

  it('stands the machine-wide median in until a project has enough runs of its own', () => {
    expect(typicalSummaryMs([]), 'nothing watched yet').toBe(SUMMARY_TYPICAL_MS);
    expect(typicalSummaryMs(runs(SUMMARY_RUNS_ENOUGH - 1, 40_000))).toBe(SUMMARY_TYPICAL_MS);
    // And says so as a different answer, not as the same number: "not watched"
    // and "watched, and it is 124 seconds" are not the same fact.
    expect(ownSummaryMedian(runs(SUMMARY_RUNS_ENOUGH - 1, 40_000))).toBeNull();
  });

  it('takes the middle of them once it does', () => {
    expect(typicalSummaryMs(runs(SUMMARY_RUNS_ENOUGH, 40_000))).toBe(40_000);
    // The middle and not the mean: one compaction that ran for an hour must not
    // drag every later bar out with it.
    expect(typicalSummaryMs([30_000, 34_000, 36_000, 38_000, 3_600_000])).toBe(36_000);
    // An even count takes the two in the middle.
    expect(typicalSummaryMs([10_000, 20_000, 30_000, 44_000, 50_000, 60_000])).toBe(37_000);
    // A length of nothing is not a run, and cannot be half of a median either.
    expect(typicalSummaryMs([0, -1, 20_000, 20_000, 20_000, 20_000, 20_000])).toBe(20_000);
  });

  it('fills the bar on the screen against that median rather than the machine-wide one', () => {
    // A project whose own runs take forty seconds, forty seconds in: over its
    // own estimate and capped, while against the machine-wide 124s the same
    // run would be a third of the way across.
    const its = foot('compacting', 40_000, 40_000);
    expect(its?.getAttribute('data-fill')).toBe('95');
    expect(its?.getAttribute('data-capped'), 'past its own estimate, waiting on the finish').toBe('true');
  });

  it('draws the same run as barely begun for a project whose runs are long', () => {
    // The other side of the same fact: forty seconds into a project that
    // usually takes twenty minutes is nowhere near done, and the bar says so.
    const slow = foot('compacting', 40_000, 1_200_000);
    expect(Number(slow?.getAttribute('data-fill'))).toBe(3);
  });

  it('falls back to the machine-wide bar for a project it has not watched', () => {
    // Exactly what the bar drew before anything was measured per project.
    const none = foot('compacting', SUMMARY_TYPICAL_MS / 2, null);
    expect(none?.getAttribute('data-fill')).toBe('48');
  });
});
