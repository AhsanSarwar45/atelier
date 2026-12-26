/**
 * A review line above the composer that outlives its review.
 *
 * The complaint: "#64 is ready for review" stayed above the composer after
 * #64 was approved, and its Approve then said "#64 is done; approve needs a
 * task that is review". The server's list was right; the window's copy never
 * read it again. Three ways the window could miss a change are covered here:
 * the change landed while the window's connection was down, a read of the
 * list failed, and an answer the server refused because the task had already
 * moved on.
 *
 * Only the network is faked: the server's answers (fetch) and its socket.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/workbench/tasks/__tests__/fixtures';
import type { Waiting } from '@/workbench/waiting';

import { tagged } from './tagged';

/** What the server's list says now, or a failed read when null. */
let listed: Waiting[] | null = [];
/** Owner actions the server was sent. */
let answered: string[] = [];

function reply(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}

async function server(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = String(input instanceof Request ? input.url : input);
  if (url.includes('/api/workbench/waiting')) {
    return listed === null ? reply(503, { error: 'busy' }) : reply(200, listed);
  }
  if (url.includes('/api/workbench/task') && init?.method === 'POST') {
    answered.push(String(init.body));
    return reply(400, { error: '#64 is done; approve needs a task that is review' });
  }
  return reply(200, []);
}

/** Every connection opened during a case, newest last. */
let opened: FakeStream[] = [];

class FakeStream {
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(readonly url: string) {
    opened.push(this);
  }
  close(): void {}
  changes(said: unknown): void {
    this.onmessage?.(tagged('changes', JSON.stringify(said)));
  }
  drop(): void {
    this.onclose?.();
  }
}

const REVIEW: Waiting = {
  key: 'review:p1:64:6', kind: 'review', importance: 'important', shows: { pinned: true, counted: true, announced: true }, projectId: 'p1', sessionId: 's1',
  task: 64, proposal: null, grid: null, row: null, col: null,
  title: 'Focus returns to + New', says: '#64 is ready for review', short: '#64 ready for review', since: 1,
};
const TASKS = new Map([[64, makeTask({ number: 64, status: 'review', sessionId: 's1', projectId: 'p1' })]]);

/** The bar as a chat draws it: the app's one list, kept current by the feed. */
async function aChatsBar() {
  vi.resetModules();
  const { useWaiting } = await import('@/workbench/waiting');
  const { WaitingBar } = await import('@/workbench/waiting-bar');
  function Bar() {
    return <WaitingBar items={useWaiting()} tasks={TASKS} onOpenTask={() => {}} />;
  }
  render(<Bar />);
}

beforeEach(() => {
  opened = [];
  answered = [];
  listed = [REVIEW];
  vi.stubGlobal('WebSocket', FakeStream);
  vi.stubGlobal('fetch', vi.fn(server));
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('a review line whose review has ended', () => {
  it('goes when the review ended while the window was away', async () => {
    await aChatsBar();
    await screen.findByText('#64 is ready for review');
    await waitFor(() => expect(opened.length).toBe(1));
    act(() => opened[0].changes({ rev: 41, reset: true }));

    // The connection drops; #64 is approved elsewhere meanwhile.
    listed = [];
    act(() => opened[0].drop());
    await waitFor(() => expect(opened.length).toBe(2), { timeout: 5000 });

    // The window comes back from where it was, and is told what changed.
    expect(opened[1].url, 'the window came back without saying where it was').toContain('changes_from=41');
    act(() => opened[1].changes({ rev: 42, changed: [{ kind: 'tasks', key: 'p1' }] }));

    await waitFor(() => expect(screen.queryByText('#64 is ready for review'), 'the line outlived a change made while the window was away').toBeNull());
  }, 10_000);

  it('comes back from a read of the list that failed', async () => {
    listed = null;
    await aChatsBar();
    // Nothing more is said on the feed: the window has to ask again itself.
    listed = [REVIEW];
    await waitFor(
      () => expect(screen.queryByText('#64 is ready for review'), 'a failed read was never tried again').not.toBeNull(),
      { timeout: 6000 },
    );
  }, 10_000);

  it('goes when its Approve is refused because the review has already ended', async () => {
    await aChatsBar();
    const line = await screen.findByTestId('waiting-line');

    listed = [];
    fireEvent.click(within(line).getByRole('button', { name: 'Approve' }));

    await waitFor(() => expect(answered.length).toBe(1));
    await waitFor(() => expect(screen.queryByText('#64 is ready for review'), 'a refused answer left the line up').toBeNull());
  });
});
