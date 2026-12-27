/**
 * A watcher's card opens its whole history, like a subagent's: every run
 * with when and why it ran, what it raised (each quote apart from its
 * objection), and older runs read a page at a time as the user scrolls up.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { WatcherHistory } from '@/workbench/watcher-history';
import { WatchersList, type WatcherRow } from '@/workbench/watchers-section';

vi.mock('next/navigation', () => ({ useSearchParams: () => new URLSearchParams() }));

let asked: Record<string, unknown>[] = [];

const NEWEST = {
  seq: 9,
  at: '2026-12-16T12:17:32Z',
  trigger: 'turn-end',
  chat: 'c1',
  status: 'warned',
  cost: 0.12,
  concerns: [{ quote: 'A physics step takes about 0.5–2 ms.', text: "This is not today's step time." }],
};
const OLDER = { seq: 3, at: '2026-12-16T09:00:00Z', trigger: 'timer', chat: 'c1', status: 'ok', cost: 0.05, concerns: [] };

vi.mock('@/lib/api', () => ({
  request: vi.fn(async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    asked.push(ask);
    if (ask.watcher === 'scribe') {
      return new Response(JSON.stringify({ runs: [{ ...OLDER, cost: null }], older: null }), { status: 200 });
    }
    if (ask.watcher === 'drift') return new Response(JSON.stringify({ runs: [], older: null }), { status: 200 });
    const page = ask.before ? { runs: [OLDER], older: null } : { runs: [NEWEST], older: 9 };
    return new Response(JSON.stringify(page), { status: 200 });
  }),
}));

beforeEach(() => {
  asked = [];
  // TanStack Virtual reads real element geometry and jsdom has none: give the
  // pane a viewport and each run its estimated height, as the chat
  // transcript's own test does. The real virtualizer runs.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 96 : 520;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("opens from the watcher's card", () => {
  const onOpen = vi.fn();
  const row = { id: 'verification', name: 'Verification guard', status: 'idle', lastRun: null, warnings: 0, paused: false } as WatcherRow;
  render(
    <WatchersList
      watchers={[row]}
      onPause={vi.fn()}
      onResume={vi.fn()}
      onRun={vi.fn()}
      onStop={vi.fn()}
      onDelete={vi.fn()}
      onConfigure={vi.fn()}
      onOpen={onOpen}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Open Verification guard history' }));
  expect(onOpen).toHaveBeenCalledWith('verification');
});

it('shows each run with what it raised, quotes apart from objections', async () => {
  render(<WatcherHistory sessionId="s1" watcher={{ id: 'verification', name: 'Verification guard' }} open onOpenChange={vi.fn()} />);
  const dialog = await screen.findByRole('dialog', { name: 'Verification guard history' });
  await within(dialog).findByText("This is not today's step time.");
  expect(asked[0]).toMatchObject({ action: 'runs', session: 's1', watcher: 'verification' });
  expect(asked[0]).not.toHaveProperty('before');
  const quote = within(dialog).getByText('A physics step takes about 0.5–2 ms.');
  expect(quote.closest('blockquote')).not.toBeNull();
  expect(within(dialog).getByText("This is not today's step time.").closest('blockquote')).toBeNull();
});

it('reads older runs a page at a time when scrolled to the top', async () => {
  render(<WatcherHistory sessionId="s1" watcher={{ id: 'verification', name: 'Verification guard' }} open onOpenChange={vi.fn()} />);
  const dialog = await screen.findByRole('dialog', { name: 'Verification guard history' });
  await within(dialog).findByText("This is not today's step time.");
  const pane = within(dialog).getByTestId('watcher-history-scroll');
  pane.scrollTop = 0;
  fireEvent.scroll(pane);
  await waitFor(() => expect(asked.some((ask) => ask.before === 9)).toBe(true));
  await within(dialog).findByText(/Timer/);
});

it('says when the cost of a run is not known', async () => {
  render(<WatcherHistory sessionId="s1" watcher={{ id: 'scribe', name: 'Scribe' }} open onOpenChange={vi.fn()} />);
  const dialog = await screen.findByRole('dialog', { name: 'Scribe history' });
  const run = await within(dialog).findByTestId('watcher-history-run');
  expect(run.textContent).toContain('Cost unknown');
  expect(run.textContent).not.toContain('$');
});

it('says so when the watcher has not run yet', async () => {
  render(<WatcherHistory sessionId="s1" watcher={{ id: 'drift', name: 'Drift guard' }} open onOpenChange={vi.fn()} />);
  const dialog = await screen.findByRole('dialog', { name: 'Drift guard history' });
  await within(dialog).findByText('Not run yet');
});
