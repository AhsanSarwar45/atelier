/**
 * A watcher's week in the watcher list (docs/designs/watchers-and-topics.md §6, §7):
 * runs, cost, notes and the share acted on; a "Rarely useful" mark; and why
 * a paused watcher was paused, or why its account could not run it.
 */
import { cleanup, render, screen, within, fireEvent } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { WatchersList, type WatcherRow } from '@/workbench/watchers-section';

afterEach(cleanup);

const handlers = { onPause: vi.fn(), onResume: vi.fn(), onRun: vi.fn(), onStop: vi.fn(), onDelete: vi.fn(), onConfigure: vi.fn() };

const GUARD: WatcherRow = {
  id: 'verification', name: 'Verification guard', status: 'idle', lastRun: null, warnings: 0, paused: false,
  stats: { runs: 12, cost: 0.84, notes: 10, acted: 1 }, rarelyUseful: true,
};

it("shows a watcher's runs, cost, notes and share acted this week", () => {
  render(<WatchersList watchers={[GUARD]} {...handlers} />);
  const row = screen.getByRole('listitem', { name: 'Verification guard' });
  const stats = row.querySelector('[data-slot="watcher-stats"]')?.textContent ?? '';
  expect(stats).toContain('12 runs');
  expect(stats).toContain('$0.84');
  expect(stats).toContain('10 notes');
  expect(stats).toContain('10% acted');
});

it('says when the cost of its runs is not known', () => {
  const costs = (stats: object) => {
    cleanup();
    render(<WatchersList watchers={[{ ...GUARD, stats: { ...GUARD.stats!, ...stats } }]} {...handlers} />);
    return document.querySelector('[data-slot="watcher-stats"]')?.textContent ?? '';
  };
  // Codex states no cost: none of the runs, then some of them.
  const none = costs({ cost: 0, unknownCost: 12 });
  expect(none).toContain('cost unknown');
  expect(none).not.toContain('$');
  expect(costs({ cost: 0.84, unknownCost: 3 })).toContain('at least $0.84');
  expect(costs({ cost: 0.84, unknownCost: 0 })).not.toContain('at least');
});

it('marks a watcher whose notes are rarely acted on', () => {
  render(<WatchersList watchers={[GUARD, { ...GUARD, id: 'scribe', name: 'Scribe', rarelyUseful: false }]} {...handlers} />);
  expect(within(screen.getByRole('listitem', { name: 'Verification guard' })).getByText('Rarely useful')).toBeTruthy();
  expect(within(screen.getByRole('listitem', { name: 'Scribe' })).queryByText('Rarely useful')).toBeNull();
});

it('says why a watcher was paused', () => {
  render(<WatchersList watchers={[{ ...GUARD, paused: true, pausedReason: 'Failed 3 times in a row' }]} {...handlers} />);
  fireEvent.click(screen.getByRole('button', { name: 'Show 1 paused' }));
  expect(within(screen.getByRole('listitem', { name: 'Verification guard' })).getByText('Failed 3 times in a row')).toBeTruthy();
});

it('shows no budget notice', () => {
  render(<WatchersList watchers={[GUARD]} {...handlers} />);
  expect(screen.queryByText(/budget/i)).toBeNull();
});

it('says why its account could not run a watcher', () => {
  const why = 'Failed to authenticate: OAuth session expired and could not be refreshed';
  render(<WatchersList watchers={[{ ...GUARD, status: 'error', unavailable: why }]} {...handlers} />);
  expect(within(screen.getByRole('listitem', { name: 'Verification guard' })).getByText(why)).toBeTruthy();
});
