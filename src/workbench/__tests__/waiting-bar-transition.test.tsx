import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { Waiting } from '@/workbench/waiting';
import { WaitingBar } from '@/workbench/waiting-bar';

const proposal: Waiting = {
  key: 'proposal:project:3', kind: 'proposal', importance: 'blocking',
  shows: { counted: true, pinned: true, announced: true },
  projectId: 'project', sessionId: 'spring', task: null, proposal: 3, grid: null, row: null, col: null,
  title: 'Update index', says: 'Proposal: Update index', short: 'Proposal waiting', since: 1,
};
const other: Waiting = { ...proposal, key: 'proposal:project:4', proposal: 4, says: 'Proposal: Review index' };
const tasks = new Map();
const bar = (...items: Waiting[]) => <WaitingBar items={items} tasks={tasks} />;

let reduced = false;
beforeEach(() => {
  reduced = false;
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: reduced && query.includes('prefers-reduced-motion'), media: query,
    addEventListener() {}, removeEventListener() {},
  }));
  // Give the bar a visible rectangle in jsdom. Check the outgoing content
  // synchronously before the first transition can finish.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return new DOMRect(16, 610, 358, this.dataset.testid === 'waiting-bar' ? 118 : 52);
  });
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(118);
  vi.stubGlobal('fetch', async () => Response.json([]));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function exitInProgress(text: string) {
  const labels = screen.queryAllByText(text);
  expect(labels, 'answered proposal vanished before the exit began').toHaveLength(1);
  for (let node: HTMLElement | null = labels[0]; node; node = node.parentElement) {
    if (node.inert || node.hasAttribute('inert')) return;
  }
  throw new Error('the outgoing proposal can still receive input');
}

it('keeps the final proposal visible but inert while closing', () => {
  const { rerender } = render(bar(proposal));
  expect(screen.getByRole('button', { name: 'Create task' })).toBeEnabled();
  expect(screen.getByText(proposal.says)).toBeVisible();
  rerender(bar());
  exitInProgress(proposal.says);
});

it('retires one proposal without resetting the other draft', () => {
  const { rerender } = render(bar(proposal, other));
  const row = screen.getAllByTestId('waiting-line')[1];
  fireEvent.click(within(row).getByRole('button', { name: 'Request changes' }));
  const draft = within(row).getByLabelText('What should change?');
  fireEvent.change(draft, { target: { value: 'Check the page numbers' } });
  rerender(bar(other));
  expect(screen.getByLabelText('What should change?')).toBe(draft);
  expect(draft).toHaveValue('Check the page numbers');
  expect(draft).toHaveFocus();
  exitInProgress(proposal.says);
});

it('removes the answered proposal immediately with reduced motion', () => {
  reduced = true;
  const { rerender } = render(bar(proposal));
  expect(screen.getByRole('button', { name: 'Create task' })).toBeEnabled();
  rerender(bar());
  expect(screen.queryByText(proposal.says)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Create task' })).toBeNull();
});

it('leaves actions available when creating a task fails', async () => {
  vi.stubGlobal('fetch', async (_url: string, options?: RequestInit) => options?.method === 'POST'
    ? Response.json({ error: 'Please retry' }, { status: 409 }) : Response.json([]));
  render(bar(proposal));
  fireEvent.click(screen.getByRole('button', { name: 'Create task' }));
  expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't answer");
  expect(screen.getByRole('button', { name: 'Create task' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Cancel' })).toBeEnabled();
});

it('keeps keyboard focus in the change request and preserves the proposal on Back', () => {
  render(bar(proposal));
  fireEvent.click(screen.getByRole('button', { name: 'Request changes' }));
  const draft = screen.getByRole('textbox', { name: 'What should change?' });
  expect(draft).toHaveFocus();
  fireEvent.change(draft, { target: { value: 'Please update the index' } });
  expect(screen.getByRole('button', { name: 'Send' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Back' }));
  expect(screen.getByRole('button', { name: 'Create task' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Work without a task' })).toBeEnabled();
});

it('keeps a long proposal inside the scrollable panel with wrapping actions', () => {
  const long = { ...proposal, says: 'Proposal: ' + 'ProjectIndex'.repeat(25) };
  render(bar(long));
  const label = screen.getByText(long.says);
  expect(label.className).toContain('overflow-wrap:anywhere');
  expect(label.closest('[data-testid="waiting-bar"]')).toHaveClass('w-full');
  expect(label.closest('.overflow-y-auto')).toHaveClass('max-h-[50dvh]');
  expect(screen.getByTestId('pin-actions')).toHaveClass('flex-wrap');
});
