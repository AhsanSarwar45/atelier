import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { AgentView } from '@/workbench/agent-view';
import { WatcherHistory } from '@/workbench/watcher-history';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function delayOlderPage(first: unknown, older: unknown) {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const before = init.body ? JSON.parse(String(init.body)).before : new URL(url, location.href).searchParams.get('before');
    if (before) await pending;
    return Response.json(before ? older : first);
  });
  return release;
}

async function reverse(pane: HTMLElement, release: () => void) {
  const height = pane.scrollHeight;
  expect(height).toBeGreaterThan(800);
  fireEvent.scroll(pane, { target: { scrollTop: 16 } });
  fireEvent.scroll(pane, { target: { scrollTop: 185 } });
  await act(async () => release());
  await waitFor(() => expect(pane).toHaveAttribute('data-can-load-older', 'false'));
  await act(async () => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  const growth = pane.scrollHeight - height;
  expect(growth).toBeGreaterThan(0);
  return pane.scrollTop - growth;
}

it('keeps the latest subagent scroll position when an older page arrives', async () => {
  const message = (id: number) => ({
    kind: 'message', id: String(id), role: 'assistant', text: `Message ${id}`, images: [], done: true, parentId: 'call',
  });
  const release = delayOlderPage(
    { items: Array.from({ length: 20 }, (_, i) => message(i + 1)), cursor: -21, hasOlder: true },
    { items: [message(0)], cursor: null, hasOlder: false },
  );
  render(<AgentView
    row={{ id: 'agent', toolCallId: 'call', kind: 'subagent', what: 'Review', state: 'done', startedAt: 0,
      agentType: null, model: null, seconds: 1, tokens: 20, calls: 0, doing: null, result: null, relayed: [] }}
    items={[]} sessionId="chat" controls={[]} mentions={{ split: text => [{ kind: 'text', text }] }} onClose={() => {}}
  />);
  await screen.findByText('Message 1');
  const pane = screen.getByTestId('agent-view-said');
  Object.defineProperty(pane, 'scrollHeight', { get: () => pane.querySelectorAll('[data-testid="message-box"]').length * 48 });
  expect(await reverse(pane, release), 'subagent history lost the scroll reversal').toBe(185);
});

it('keeps the latest watcher scroll position when an older page arrives', async () => {
  const run = (seq: number) => ({ seq, at: '2026-12-16T12:17:32Z', trigger: 'timer', chat: 'chat', status: 'ok' });
  const release = delayOlderPage(
    { runs: Array.from({ length: 12 }, (_, i) => run(13 - i)), older: 2 },
    { runs: [run(1)], older: null },
  );
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 96 : 520;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
  render(<WatcherHistory sessionId="chat" watcher={{ id: 'scribe', name: 'Scribe' }} open onOpenChange={() => {}} />);
  const pane = screen.getByTestId('watcher-history-scroll');
  Object.defineProperty(pane, 'scrollHeight', {
    get: () => parseFloat(pane.querySelector('[data-index]')?.parentElement?.style.height ?? '0'),
  });
  pane.scrollTo = (options: ScrollToOptions | number = {}, y?: number) => {
    pane.scrollTop = (typeof options === 'number' ? y : options.top) ?? 0;
  };
  await waitFor(() => expect(pane).toHaveAttribute('data-can-load-older', 'true'));
  expect(await reverse(pane, release), 'watcher history lost the scroll reversal').toBe(185);
});
