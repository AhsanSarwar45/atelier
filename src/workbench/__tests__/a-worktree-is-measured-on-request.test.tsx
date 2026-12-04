/**
 * The worktree list shows a checkout's size only once somebody measures it:
 * each row without a size has a Measure button, and the size it measures
 * stays in the row.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { WorktreeBadge } from '@/workbench/worktree-badge';

const request = vi.fn();
vi.mock('@/lib/api', () => ({ request: (...args: unknown[]) => request(...args) }));

const GB = 1024 ** 3;
const TREES = {
  trees: [
    { path: '/work/shop', name: 'shop', branch: 'main', isMain: true, dirty: false, bytes: null, chats: [] },
    { path: '/work/trees/search', name: 'search', branch: 'search', isMain: false, dirty: false, bytes: null,
      chats: [{ sessionId: 'chat-1', title: 'Build search', state: 'idle' }] },
    { path: '/work/trees/cart', name: 'cart', branch: 'cart-redo', isMain: false, dirty: false, bytes: 2 * GB, chats: [] },
  ],
};

let measure: (path: string) => Promise<{ ok: boolean; json: () => Promise<unknown> }>;

beforeEach(() => {
  measure = async () => ({ ok: true, json: async () => ({ bytes: 1.5 * GB }) });
  request.mockImplementation(async (url: string, init?: { body?: string }) => {
    const body = init?.body ? JSON.parse(init.body) : {};
    if (url === '/api/workbench/command' && body.type === 'worktrees.list') return { ok: true, json: async () => TREES };
    if (url === '/api/workbench/command' && body.type === 'worktree.measure') return measure(body.path);
    return { ok: true, json: async () => ({ ok: true }) };
  });
});
afterEach(() => vi.clearAllMocks());

async function open() {
  render(<WorktreeBadge sessionId="chat-1" projectPath="/work/shop" cwd="/work/trees/search">
    <button type="button" data-testid="worktree-badge">search</button>
  </WorktreeBadge>);
  await waitFor(() => expect(screen.getByTestId('worktree-badge')).toHaveAttribute('aria-haspopup', 'dialog'));
  fireEvent.click(screen.getByTestId('worktree-badge'));
  await screen.findByTestId('worktree-popup');
}

const row = (name: string) =>
  screen.getAllByTestId('worktree-row').find((one) => one.getAttribute('data-name') === name)!;

describe('a worktree is measured on request', () => {
  it('shows a Measure button, not a size, for a worktree nobody measured', async () => {
    await open();
    expect(within(row('search')).getByRole('button', { name: 'Measure search' })).toBeVisible();
    expect(row('search')).not.toHaveTextContent(/\d (KB|MB|GB)/);
  });

  it('measures that one worktree when its button is pressed and shows the size in its row', async () => {
    await open();
    fireEvent.click(within(row('search')).getByRole('button', { name: 'Measure search' }));
    await waitFor(() => expect(row('search')).toHaveTextContent('1.5 GB'));
    expect(row('shop')).not.toHaveTextContent(/\d (KB|MB|GB)/);
  });

  it('says it is measuring while the size is on its way', async () => {
    let finish: (value: { ok: boolean; json: () => Promise<unknown> }) => void = () => {};
    measure = () => new Promise((done) => { finish = done; });
    await open();
    fireEvent.click(within(row('search')).getByRole('button', { name: 'Measure search' }));
    const busy = await within(row('search')).findByRole('button', { name: 'Measuring search' });
    expect(busy).toBeDisabled();
    finish({ ok: true, json: async () => ({ bytes: 1.5 * GB }) });
    await waitFor(() => expect(row('search')).toHaveTextContent('1.5 GB'));
  });

  it('says so in the row when a measure fails', async () => {
    measure = async () => ({ ok: false, json: async () => ({ error: 'The folder is gone.' }) });
    await open();
    fireEvent.click(within(row('search')).getByRole('button', { name: 'Measure search' }));
    expect(await within(row('search')).findByText("Couldn't measure")).toBeVisible();
    expect(within(row('search')).getByRole('button', { name: 'Measure search' })).toBeEnabled();
  });

  it('shows a size the server already measured, with a button to measure it again', async () => {
    await open();
    expect(row('cart')).toHaveTextContent('2.0 GB');
    expect(within(row('cart')).getByRole('button', { name: 'Measure cart again' })).toBeVisible();
  });

  it('offers Measure as a real button the keyboard can reach', async () => {
    await open();
    const button = within(row('search')).getByRole('button', { name: 'Measure search' });
    expect(button.tagName).toBe('BUTTON');
    button.focus();
    expect(button).toHaveFocus();
  });
});
