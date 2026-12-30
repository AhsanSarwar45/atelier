/**
 * Stopped: the agent's process runs and does nothing. Closed: the process
 * ended. Both words are the same for a chat and for a worker, and closed
 * workers are folded away.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { chatState } from '@/workbench/chat-state';
import type { RestoreRow, SessionState } from '@/workbench/protocol';
import { WorkersList } from '@/workbench/workers-section';

vi.mock('next/navigation', () => ({ useSearchParams: () => new URLSearchParams() }));

afterEach(cleanup);

const worker = (id: string, state: SessionState) =>
  ({ sessionId: id, name: id, provider: 'claude', state, parentSessionId: 'o1' }) as unknown as RestoreRow;

const word = (state: SessionState) => chatState({ state, label: '', detail: null, call: null, since: null }).word;

it('a chat without a process is Closed, and one that was stopped is Stopped', () => {
  expect([word('dormant'), word('stopped')]).toEqual(['Closed', 'Stopped']);
});

it('a new chat whose agent is still starting is Starting, not Ready', () => {
  const read = chatState({ state: 'starting', label: '', detail: null, call: null, since: 5_000, spokenIn: false });
  expect(read.word).toBe('Starting');
  expect(read.since, 'a clock counts on a chat nobody has written in').toBeNull();
});

it('closed workers are folded under Closed, and stopped ones stay listed with Close', () => {
  render(<WorkersList workers={[worker('a', 'stopped'), worker('b', 'dormant'), worker('c', 'dormant')]} onOpen={vi.fn()} />);
  const listed = screen.getAllByTestId('agent-card');
  expect(listed.map((card) => card.getAttribute('aria-label'))).toEqual(['a']);
  expect(within(listed[0]).getByRole('button', { name: 'Close chat' })).toBeTruthy();
  const toggle = screen.getByTestId('toggle-stopped-agents');
  expect(toggle.textContent?.trim()).toBe('Show 2 closed');
  fireEvent.click(toggle);
  const closed = screen.getAllByTestId('agent-card').slice(1);
  expect(closed.map((card) => within(card).queryByRole('button', { name: 'Close chat' }))).toEqual([null, null]);
});
