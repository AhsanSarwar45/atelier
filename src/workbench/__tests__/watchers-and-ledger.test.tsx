/**
 * The Watchers section of the chat's details and the Ledger view
 * (docs/designs/ledgers-and-watchers.md, How it looks).
 *
 * A watcher card shows its name, status, last run and warning count, with
 * Pause or Resume, Run now and Open; paused watchers sit behind a "Show N
 * paused" toggle, as finished subagents do. The ledger shows the chat's charter,
 * then its entries, filtered by type, each linking to the chat it came from.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { LedgerView, type LedgerEntry } from '@/workbench/ledger-view';
import { WatchersList, type WatcherRow } from '@/workbench/watchers-section';

afterEach(cleanup);

const WATCHERS: WatcherRow[] = [
  { id: 'redundancy', name: 'Redundancy guard', status: 'warned', lastRun: '2026-12-01T10:00:00.000Z', warnings: 2, paused: false, chat: 'side-1' },
  { id: 'scribe', name: 'Scribe', status: 'idle', lastRun: null, warnings: 0, paused: true, chat: 'side-2' },
];

function watchers(over: Partial<Parameters<typeof WatchersList>[0]> = {}) {
  const props = { watchers: WATCHERS, onPause: vi.fn(), onResume: vi.fn(), onRun: vi.fn(), onOpen: vi.fn(), onStop: vi.fn(), onDelete: vi.fn(), onConfigure: vi.fn(), ...over };
  render(<WatchersList {...props} />);
  return props;
}

it('shows each watcher with its status, last run and warnings', () => {
  watchers();
  const guard = screen.getByRole('listitem', { name: 'Redundancy guard' });
  expect(within(guard).getByText('Warned')).toBeTruthy();
  expect(guard.querySelector('[data-slot="watcher-warnings"]')?.textContent).toBe('2');
  fireEvent.click(screen.getByRole('button', { name: 'Show 1 paused' }));
  const scribe = screen.getByRole('listitem', { name: 'Scribe' });
  expect(within(scribe).getByText('Paused')).toBeTruthy();
  expect(within(scribe).getByText('Not run yet')).toBeTruthy();
});

it('pauses, resumes, runs and opens a watcher', () => {
  const props = watchers();
  const guard = screen.getByRole('listitem', { name: 'Redundancy guard' });
  fireEvent.click(within(guard).getByRole('button', { name: 'Pause' }));
  expect(props.onPause).toHaveBeenCalledWith('redundancy');
  fireEvent.click(within(guard).getByRole('button', { name: 'Run now' }));
  expect(props.onRun).toHaveBeenCalledWith('redundancy');
  fireEvent.click(within(guard).getByRole('button', { name: 'Open Redundancy guard' }));
  expect(props.onOpen).toHaveBeenCalledWith('side-1');
  fireEvent.click(screen.getByRole('button', { name: 'Show 1 paused' }));
  const scribe = screen.getByRole('listitem', { name: 'Scribe' });
  fireEvent.click(within(scribe).getByRole('button', { name: 'Resume' }));
  expect(props.onResume).toHaveBeenCalledWith('scribe');
});

it('says so when there are no watchers', () => {
  watchers({ watchers: [] });
  expect(screen.getByText('No watchers')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Add watcher' })).toBeTruthy();
});

const CHARTER = {
  goal: 'Tile lookup below 2 ms',
  done_when: ['cargo bench tile_lookup median below 2 ms'],
  constraints: [{ text: 'No new dependencies', source: 'owner' }],
  non_goals: ['Not rewriting the renderer'],
};

const ENTRIES: LedgerEntry[] = [
  { id: 1, type: 'tried', status: 'settled', title: 'Cache the tile index in a HashMap', chat: 'chat-a', chatTitle: 'Tiles', review: false },
  { id: 2, type: 'measured', status: 'stale', title: 'Tile lookup: 9.1 ms median', chat: 'chat-b', chatTitle: 'Bench', review: false },
  { id: 3, type: 'decided', status: 'settled', title: 'Keep the sorted Vec', chat: 'chat-a', chatTitle: 'Tiles', review: true },
];

function ledger(over: Partial<Parameters<typeof LedgerView>[0]> = {}) {
  const props = { charter: CHARTER, entries: ENTRIES, onOpenChat: vi.fn(), ...over };
  render(<LedgerView {...props} />);
  return props;
}

it('shows the charter above the entries', () => {
  ledger();
  const charter = screen.getByRole('region', { name: 'Charter' });
  expect(within(charter).getByText('Tile lookup below 2 ms')).toBeTruthy();
  expect(within(charter).getByText('Not rewriting the renderer')).toBeTruthy();
  expect(screen.getAllByRole('listitem')).toHaveLength(3);
});

it('filters entries by type', () => {
  ledger();
  fireEvent.click(screen.getByRole('radio', { name: 'Measured' }));
  const rows = screen.getAllByRole('listitem');
  expect(rows).toHaveLength(1);
  expect(within(rows[0]!).getByText('Tile lookup: 9.1 ms median')).toBeTruthy();
  expect(within(rows[0]!).getByText('Stale')).toBeTruthy();
});

it('flags a decision for review and opens the chat an entry came from', () => {
  const props = ledger();
  const decision = screen.getByRole('listitem', { name: 'Keep the sorted Vec' });
  expect(within(decision).getByText('Needs review')).toBeTruthy();
  fireEvent.click(within(decision).getByRole('link', { name: 'Tiles' }));
  expect(props.onOpenChat).toHaveBeenCalledWith('chat-a');
});

it('says so when the ledger is empty and keeps a long title inside its row', () => {
  ledger({ entries: [] });
  expect(screen.getByText('No entries')).toBeTruthy();
  cleanup();
  const long = 'A very long approach name '.repeat(20).trim();
  ledger({ entries: [{ ...ENTRIES[0]!, title: long }] });
  const row = screen.getByRole('listitem', { name: long });
  expect(row.querySelector('[data-truncate]')).not.toBeNull();
});
