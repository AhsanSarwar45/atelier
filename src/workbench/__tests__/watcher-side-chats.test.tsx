/**
 * A watcher is a side chat of its own, drawn as a worker is
 * (docs/designs/ledgers-and-watchers.md, How it looks): its card shows the
 * account, model and effort that chat runs on with the same stats a worker
 * card has, opens that chat, stops a run, is deleted with its chat, and
 * changes its account and model from the same menu the Workers picker uses.
 * There is no runs panel, and a card's stats wrap rather than run off it.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import type { ProfileChoice, RestoreRow } from '@/workbench/protocol';
import type { ProviderAvailability } from '@/workbench/providers';
import { WatchersList, WatchersSection, type WatcherRow } from '@/workbench/watchers-section';
import { WorkersList, workersOf } from '@/workbench/workers-section';

vi.mock('next/navigation', () => ({ useSearchParams: () => new URLSearchParams() }));
vi.mock('@/workbench/use-session', async (original) => ({
  ...(await original<typeof import('@/workbench/use-session')>()),
  sendCommand: vi.fn(async () => ({ models: [], efforts: [] })),
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const WATCHER: WatcherRow = {
  id: 'redundancy',
  name: 'Redundancy guard',
  status: 'idle',
  lastRun: null,
  warnings: 0,
  paused: false,
  chat: 'side-1',
  provider: 'claude',
  profile: 'work',
  model: 'claude-opus-4-1',
  effort: 'high',
};

const WORKER = {
  sessionId: 'w1',
  name: 'Bench tiles',
  provider: 'claude',
  state: 'idle',
  parentSessionId: 'o1',
  model: 'claude-opus-4-1',
  origin: 'app',
} as unknown as RestoreRow;

const ACCOUNTS: Partial<Record<'claude', ProfileChoice[]>> = {
  claude: [
    { id: 'system', provider: 'claude', name: 'Personal', system: true },
    { id: 'work', provider: 'claude', name: 'Work', system: false },
  ],
};
const PROVIDERS = [
  { provider: 'claude', name: 'Claude', available: true, path: '/bin/claude', installUrl: '', models: [] },
] as ProviderAvailability[];

function list(over: Partial<Parameters<typeof WatchersList>[0]> = {}) {
  const props = {
    watchers: [WATCHER],
    onPause: vi.fn(),
    onResume: vi.fn(),
    onRun: vi.fn(),
    onOpen: vi.fn(),
    onStop: vi.fn(),
    onDelete: vi.fn(),
    onConfigure: vi.fn(),
    accounts: ACCOUNTS,
    providers: PROVIDERS,
    ...over,
  };
  render(<WatchersList {...props} />);
  return props;
}

const slot = (card: HTMLElement, name: string) => card.querySelector(`[data-slot="${name}"]`)?.textContent?.trim() ?? null;

it("a watcher card shows its chat's model and effort as a worker card shows them", () => {
  list();
  render(<WorkersList workers={[WORKER]} onOpen={vi.fn()} />);
  const [watcher, worker] = screen.getAllByTestId('agent-card');
  expect(slot(watcher, 'agent-card-model')).toBeTruthy();
  expect(slot(watcher, 'agent-card-model')).toBe(slot(worker, 'agent-card-model'));
  expect(slot(watcher, 'agent-card-effort')).toMatch(/high/i);
  expect(slot(watcher, 'agent-card-account')).toMatch(/work/i);
});

it('a watcher with no model of its own shows none rather than its provider', () => {
  // The old list named the provider when the watcher had no model.
  list({ watchers: [{ ...WATCHER, model: null, provider: 'claude' } as WatcherRow] });
  const card = screen.getByTestId('agent-card');
  expect(slot(card, 'agent-card-model')).toBeNull();
  expect(card.textContent).not.toMatch(/\bclaude\b/);
});

it('opening a watcher opens its chat', () => {
  const props = list();
  fireEvent.click(within(screen.getByTestId('agent-card')).getByRole('button', { name: 'Open Redundancy guard' }));
  expect(props.onOpen).toHaveBeenCalledWith('side-1');
});

it('a checking watcher is stopped from its card, and any watcher is deleted after a confirmation', async () => {
  list();
  expect(within(screen.getByTestId('agent-card')).queryByRole('button', { name: 'Stop' })).toBeNull();
  cleanup();
  const props = list({ watchers: [{ ...WATCHER, status: 'checking', current: { chat: 'o1', trigger: 'turn-end', since: new Date().toISOString() } }] });
  const card = screen.getByTestId('agent-card');
  const stop = within(card).getByRole('button', { name: 'Stop' });
  expect(stop.querySelector('svg')).toBeTruthy();
  fireEvent.click(stop);
  expect(props.onStop).toHaveBeenCalledWith('redundancy');

  fireEvent.click(within(card).getByRole('button', { name: 'Delete watcher' }));
  expect(props.onDelete).not.toHaveBeenCalled();
  const dialog = await screen.findByRole('alertdialog');
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }));
  expect(props.onDelete).toHaveBeenCalledWith('redundancy');
});

it("a watcher's account and model are changed from its card", async () => {
  const props = list();
  const button = within(screen.getByTestId('agent-card')).getByRole('button', { name: 'Account and model' });
  expect(button.querySelector('svg')).toBeTruthy();
  fireEvent.pointerDown(button, { button: 0, pointerType: 'mouse' });
  const menu = await screen.findByRole('menu');
  const picked = within(menu).getByRole('menuitemradio', { name: /Work/ });
  expect(picked.getAttribute('aria-checked')).toBe('true');
  expect(within(menu).getByTestId('watcher-runs-on-model-picker')).toBeTruthy();
  expect(within(menu).getByTestId('watcher-runs-on-effort-picker')).toBeTruthy();
  fireEvent.click(within(menu).getByRole('menuitemradio', { name: /Personal/ }));
  expect(props.onConfigure).toHaveBeenCalledWith('redundancy', expect.objectContaining({ provider: 'claude', profileId: 'system' }));
});

it('the watchers section opens the chat instead of a runs panel', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ watchers: [WATCHER], presets: [] }), { status: 200 })));
  const onOpenChat = vi.fn();
  render(<WatchersSection sessionId="o1" onOpenChat={onOpenChat} />);
  const open = await screen.findByRole('button', { name: 'Open Redundancy guard' });
  fireEvent.click(open);
  await waitFor(() => expect(onOpenChat).toHaveBeenCalledWith('side-1'));
  expect(screen.queryByTestId('watcher-runs')).toBeNull();
});

it("a card's stats wrap onto another line instead of being cut off", () => {
  list({ watchers: [{ ...WATCHER, warnings: 3, entries: 12 }] });
  const stats = screen.getByTestId('agent-card').querySelector('[data-slot="agent-card-stats"]') as HTMLElement;
  expect(stats).toBeTruthy();
  expect(stats.className).toMatch(/\bflex-wrap\b/);
  expect(stats.className).not.toMatch(/\boverflow-hidden\b/);
});

it("a watcher's chat is not one of the chat's workers", () => {
  const side = { ...WORKER, sessionId: 'side-1', name: 'Redundancy guard', origin: 'watcher' } as unknown as RestoreRow;
  const self = { ...WORKER, sessionId: 'o1', parentSessionId: null } as unknown as RestoreRow;
  expect(workersOf([self, WORKER, side], 'o1').map((row) => row.sessionId)).toEqual(['w1']);
});

it("a watcher card's new controls are named buttons that work from the keyboard", async () => {
  list();
  const card = screen.getByTestId('agent-card');
  const account = within(card).getByRole('button', { name: 'Account and model' });
  account.focus();
  expect(document.activeElement).toBe(account);
  fireEvent.keyDown(account, { key: 'Enter' });
  expect(await screen.findByRole('menu')).toBeTruthy();
  fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
  const remove = within(card).getByRole('button', { name: 'Delete watcher' });
  remove.focus();
  expect(document.activeElement).toBe(remove);
  fireEvent.click(remove);
  expect(await screen.findByRole('alertdialog')).toBeTruthy();
});
