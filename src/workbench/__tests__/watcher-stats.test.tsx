/**
 * A watcher's week in the watcher list (docs/designs/watchers-and-topics.md §6, §7):
 * runs, cost, notes and the share acted on; a "Rarely useful" mark; and why
 * a paused watcher was paused.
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

it('says when the daily budget is spent and the watchers wait for midnight', () => {
  render(<WatchersList watchers={[GUARD]} budget={{ dollars: 20, cost: 20.4, spent: true }} {...handlers} />);
  expect(screen.getByRole('status').textContent).toContain('$20.00 spent');
});

it('says nothing about a budget not yet spent', () => {
  render(<WatchersList watchers={[GUARD]} budget={{ dollars: 20, cost: 3, spent: false }} {...handlers} />);
  expect(screen.queryByTestId('watcher-budget-spent')).toBeNull();
});
