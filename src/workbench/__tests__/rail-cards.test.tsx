/**
 * Workers, watchers and subagents in the chat's details are one kind of card
 * (docs/designs/ledgers-and-watchers.md, How it looks): the same box, a kind
 * icon, the name, the shared state chip, and actions drawn as icon buttons
 * named for a screen reader and a tooltip. The Ledger view sits on the same
 * padding as the Agents view and marks each entry's type with an icon.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import type { SubagentRow } from '@/workbench/fold';
import { LedgerView, type LedgerEntry } from '@/workbench/ledger-view';
import type { RestoreRow } from '@/workbench/protocol';
import { SubagentPanel } from '@/workbench/subagent-panel';
import { WatchersList, WatchersSection } from '@/workbench/watchers-section';
import { WorkersList } from '@/workbench/workers-section';

vi.mock('next/navigation', () => ({ useSearchParams: () => new URLSearchParams() }));

afterEach(cleanup);

const WORKER = { sessionId: 'w1', name: 'Bench tiles', provider: 'claude', state: 'idle', parentSessionId: 'o1' } as unknown as RestoreRow;

const SUBAGENT: SubagentRow = {
  id: 'a1',
  toolCallId: null,
  kind: 'subagent',
  what: 'Profile the tile lookup',
  agentType: null,
  model: null,
  state: 'running',
  startedAt: Date.now(),
  seconds: 3,
  tokens: 0,
  calls: 0,
  doing: null,
  result: null,
  relayed: [],
};

const WATCHER = { id: 'redundancy', name: 'Redundancy guard', status: 'idle' as const, lastRun: null, warnings: 0, paused: false, chat: 'side-1' };
const MORE = { onStop: vi.fn(), onDelete: vi.fn(), onConfigure: vi.fn() };

function drawAll() {
  render(
    <>
      <WorkersList workers={[WORKER]} onOpen={vi.fn()} />
      <SubagentPanel items={[]} agents={[SUBAGENT]} sessionId="o1" controls={[]} />
      <WatchersList watchers={[WATCHER]} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE} />
    </>,
  );
  return screen.getAllByTestId('agent-card');
}

it('workers, subagents and watchers are drawn as the same card', () => {
  const cards = drawAll();
  expect(cards.map((card) => card.getAttribute('data-card-kind'))).toEqual(['worker', 'subagent', 'watcher']);
  const boxes = new Set(cards.map((card) => card.className));
  expect(boxes.size).toBe(1);
  for (const card of cards) {
    expect(card.querySelector('[data-slot="agent-card-icon"] svg, [data-slot="agent-card-icon"] img')).toBeTruthy();
    expect(card.querySelector('[data-slot="agent-card-state"]')).toBeTruthy();
  }
});

it('a card names its kind beside the icon', () => {
  const [worker, agent, watcher] = drawAll();
  expect(within(worker).getByText(/^worker$/i)).toBeTruthy();
  expect(within(agent).getByText(/^subagent$/i)).toBeTruthy();
  expect(within(watcher).getByText(/^watcher$/i)).toBeTruthy();
});

it("a watcher's actions are named icon buttons", () => {
  const [, , watcher] = drawAll();
  for (const name of ['Pause', 'Run now']) {
    const button = within(watcher).getByRole('button', { name });
    expect(button.querySelector('svg')).toBeTruthy();
    expect(button.textContent?.trim()).toBe('');
  }
});

it('adding a watcher is a button with an icon', () => {
  render(<WatchersList watchers={[]} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE} onAdd={vi.fn()} />);
  expect(screen.getByRole('button', { name: 'Add watcher' }).querySelector('svg')).toBeTruthy();
});

it('the watchers section itself has the add button with an icon when it has watchers', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ watchers: [WATCHER] }), { status: 200 })));
  render(<WatchersSection sessionId="o1" />);
  const add = await screen.findByRole('button', { name: 'Add watcher' });
  expect(add.querySelector('svg')).toBeTruthy();
  vi.unstubAllGlobals();
});

const ENTRIES: LedgerEntry[] = [
  { id: 1, type: 'tried', status: 'settled', title: 'Cache the tile index in a HashMap', chat: 'c1', chatTitle: 'Tiles', review: false },
  { id: 2, type: 'measured', status: 'noisy', title: 'tile lookup: 9.1 ms median', chat: 'c2', chatTitle: 'Bench', review: false },
];

it('the ledger is padded like the agents view and each entry wears its type icon', () => {
  render(<LedgerView entries={ENTRIES} onOpenChat={vi.fn()} />);
  expect(screen.getByTestId('ledger-view').className).toMatch(/\bpx-3\b/);
  const rows = screen.getAllByTestId('ledger-entry');
  expect(rows).toHaveLength(2);
  for (const row of rows) {
    expect(row.querySelector('[data-slot="ledger-type-icon"] svg')).toBeTruthy();
    expect(row.querySelector('[data-slot="ledger-status"]')).toBeTruthy();
  }
});

it('a long name is truncated on one line instead of widening the card', () => {
  const long = 'A watcher with a very long name '.repeat(8).trim();
  render(<WatchersList watchers={[{ ...WATCHER, name: long }]} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE} />);
  const card = screen.getByTestId('agent-card');
  expect(card.className).toMatch(/\bmin-w-0\b/);
  const name = within(card).getByText(long);
  expect(name.className).toMatch(/\btruncate\b/);
});

it("a watcher card opens its chat from the keyboard, as a named button", () => {
  const onOpen = vi.fn();
  render(<WatchersList watchers={[WATCHER]} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={onOpen} {...MORE} />);
  const open = within(screen.getByTestId('agent-card')).getByRole('button', { name: 'Open Redundancy guard' });
  open.focus();
  expect(document.activeElement).toBe(open);
  open.click();
  expect(onOpen).toHaveBeenCalledWith('side-1');
});

it('a worker card shows its model, how long it has been at it and what it is doing now', () => {
  const busy = {
    ...WORKER,
    model: 'claude-opus-5-5',
    state: 'running_tool',
    activity: 'Running tests',
    busySince: new Date(Date.now() - 65_000).toISOString(),
  } as unknown as RestoreRow;
  render(<WorkersList workers={[busy]} onOpen={vi.fn()} />);
  const card = screen.getByTestId('agent-card');
  expect(card.querySelector('[data-slot="agent-card-model"]')?.textContent?.trim()).toBeTruthy();
  expect(card.querySelector('[data-slot="agent-card-for"]')?.textContent).toMatch(/1m/);
  expect(card.querySelector('[data-slot="agent-card-state"]')?.textContent).toMatch(/Running tests/);
});

it('a watcher card shows its model, its runs, what it recorded and warned, and what it is checking now', () => {
  const checking = {
    ...WATCHER,
    status: 'checking' as const,
    provider: 'claude',
    model: 'claude-haiku-5-5',
    runs: 4,
    entries: 3,
    warnings: 2,
    lastRun: new Date(Date.now() - 120_000).toISOString(),
    current: { chat: 'w1', chatName: 'Bench tiles', trigger: 'turn-end', since: new Date(Date.now() - 5_000).toISOString() },
  };
  render(<WatchersList watchers={[checking]} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE} />);
  const card = screen.getByTestId('agent-card');
  expect(card.querySelector('[data-slot="agent-card-model"]')?.textContent?.trim()).toBeTruthy();
  for (const [slot, text] of [['watcher-runs', '4'], ['watcher-entries', '3'], ['watcher-warnings', '2']]) {
    const stat = card.querySelector(`[data-slot="${slot}"]`);
    expect(stat?.textContent, slot).toMatch(new RegExp(`\\b${text}\\b`));
    expect(stat?.querySelector('svg'), `${slot} has no icon`).toBeTruthy();
  }
  expect(card.querySelector('[data-slot="agent-card-state"]')?.textContent).toMatch(/Checking Bench tiles/);
});

const worker = (id: string, state: string) =>
  ({ ...WORKER, sessionId: id, name: `Worker ${id}`, state }) as unknown as RestoreRow;

it('workers and watchers put finished ones behind the same toggle subagents use', () => {
  render(
    <>
      <WorkersList workers={[worker('a', 'running_tool'), worker('b', 'stopped'), worker('c', 'dormant'), worker('d', 'dormant')]} onOpen={vi.fn()} />
      <WatchersList
        watchers={[WATCHER, { ...WATCHER, id: 'scribe', name: 'Scribe', paused: true }]}
        onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE}
      />
    </>,
  );
  expect(screen.getAllByTestId('agent-card')).toHaveLength(3);
  const toggles = screen.getAllByTestId('toggle-stopped-agents');
  expect(toggles.map((t) => t.textContent?.trim())).toEqual(['Show 2 asleep', 'Show 1 paused']);
  for (const toggle of toggles) fireEvent.click(toggle);
  expect(screen.getAllByTestId('agent-card')).toHaveLength(6);
  expect(screen.getAllByTestId('toggle-stopped-agents').map((t) => t.textContent?.trim())).toEqual(['Hide 2 asleep', 'Hide 1 paused']);
});

it('a stopped or failed worker still holds its process, so it stays in the list with the loaded ones', () => {
  render(<WorkersList workers={[worker('b', 'stopped'), worker('c', 'errored'), worker('d', 'idle')]} onOpen={vi.fn()} />);
  expect(screen.getAllByTestId('agent-card').map((card) => card.getAttribute('aria-label'))).toEqual(['Worker b', 'Worker c', 'Worker d']);
  expect(screen.queryByTestId('toggle-stopped-agents')).toBeNull();
});

it('a worker with a process offers Close chat, as the chat list does; an asleep one does not', () => {
  render(<WorkersList workers={[worker('a', 'idle'), worker('b', 'stopped'), worker('c', 'dormant')]} onOpen={vi.fn()} />);
  fireEvent.click(screen.getByTestId('toggle-stopped-agents'));
  const cards = screen.getAllByTestId('agent-card');
  expect(cards.map((card) => within(card).queryByRole('button', { name: 'Close chat' }) !== null)).toEqual([true, true, false]);
});

it('a long list of workers or watchers is virtualised like a long list of subagents', () => {
  const many = Array.from({ length: 30 }, (_, n) => worker(`w${n}`, 'running_tool'));
  const watchers = Array.from({ length: 30 }, (_, n) => ({ ...WATCHER, id: `v${n}`, name: `Watcher ${n}` }));
  render(
    <>
      <div data-testid="chat-right-rail-body" style={{ height: 400, overflow: 'auto' }}>
        <WorkersList workers={many} onOpen={vi.fn()} />
        <WatchersList watchers={watchers} onPause={vi.fn()} onResume={vi.fn()} onRun={vi.fn()} onOpen={vi.fn()} {...MORE} />
      </div>
    </>,
  );
  const lists = screen.getAllByTestId('virtual-agent-list');
  expect(lists.map((list) => list.getAttribute('data-count'))).toEqual(['30', '30']);
});
