/**
 * Where a proposal's task is worked on: Create task is a split button whose
 * menu picks a new worktree, the project folder or an existing worktree. A
 * chat in the project folder defaults to a new worktree; a chat already in a
 * worktree defaults to staying there.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import { forgetProposalReads } from '@/workbench/tasks/task-card';
import type { TaskProposal, TaskWidget } from '@/workbench/tasks/types';

const answerProposal = vi.fn();
const proposal = vi.fn();
const worktrees = vi.fn();
vi.mock('@/lib/api', async (original) => ({
  ...(await original<typeof import('@/lib/api')>()),
  tasks: {
    act: vi.fn(),
    list: vi.fn(async () => []),
    get: vi.fn(),
    proposal: (...args: unknown[]) => proposal(...args),
    answerProposal: (...args: unknown[]) => answerProposal(...args),
    worktrees: (...args: unknown[]) => worktrees(...args),
  },
}));
vi.mock('@/workbench/live', async (original) => ({
  ...(await original<typeof import('@/workbench/live')>()),
  useLiveSessions: () => [{ id: 's1', state: 'idle', cwd: '/repo' }],
}));
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  usePathname: () => '/project',
}));

const draft: TaskProposal = {
  projectId: 'p1', id: 3, sessionId: 's1', type: 'bug', title: 'Fix the export', why: 'Exports drop the last line',
  plan: { symptom: 'Last line missing', reproduction: 'Export a chat' }, status: 'pending', taskNumber: null, createdAt: 1, decidedAt: null,
};
const widget: TaskWidget = { type: 'task', event: 'propose', proposal: draft };

const MAIN = '/repo';
const BADGE = '/repo/worktrees/fix-badge';
const LONG = `${'a-very-long-worktree-name-'.repeat(5)}end`;
/** The project's checkouts, with chat s1 in `here`. */
const trees = (here: string) => [
  { path: MAIN, name: 'repo', branch: 'main', isMain: true, dirty: false, bytes: 0, chats: here === MAIN ? [{ sessionId: 's1', title: 'Export', state: 'idle' }] : [] },
  { path: BADGE, name: 'fix-badge', branch: 'fix/badge', isMain: false, dirty: false, bytes: 0, chats: here === BADGE ? [{ sessionId: 's1', title: 'Export', state: 'idle' }] : [] },
  { path: `/repo/worktrees/${LONG}`, name: LONG, branch: LONG, isMain: false, dirty: true, bytes: 0, chats: [] },
];

beforeEach(() => {
  // Each test answers proposal 3 afresh.
  forgetProposalReads();
  answerProposal.mockReset();
  answerProposal.mockResolvedValue({ proposal: { ...draft, status: 'created', taskNumber: 9, decidedAt: 2 }, task: null, summary: '' });
  proposal.mockReset();
  proposal.mockResolvedValue(draft);
  worktrees.mockReset();
});

/** Opens the Create task menu from the keyboard and returns it. */
async function openMenu(): Promise<HTMLElement> {
  const arrow = await screen.findByRole('button', { name: 'Where to work' });
  arrow.focus();
  await act(async () => { fireEvent.keyDown(arrow, { key: 'Enter' }); });
  return screen.findByRole('menu');
}

async function create() {
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Create task' })); });
  await waitFor(() => expect(answerProposal).toHaveBeenCalled());
  return answerProposal.mock.calls[0];
}

describe('where a proposal\'s task is worked on', () => {
  it('a chat in the project folder starts the task in a new worktree by default', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    render(<ChatWidgetView widget={widget} />);
    const menu = await openMenu();
    expect(within(menu).getByRole('menuitemradio', { name: /New worktree/ })).toHaveAttribute('aria-checked', 'true');
    await act(async () => { fireEvent.keyDown(menu, { key: 'Escape' }); });
    expect(screen.getByTestId('work-in-line')).toHaveTextContent('new worktree');
    const call = await create();
    expect(call.slice(0, 3)).toEqual(['p1', 3, 'create']);
    expect(call[4]).toEqual({ new: true });
  });

  it('a chat already in a worktree keeps the task there by default', async () => {
    worktrees.mockResolvedValue(trees(BADGE));
    render(<ChatWidgetView widget={widget} />);
    const menu = await openMenu();
    expect(within(menu).getByRole('menuitemradio', { name: /fix-badge/ })).toHaveAttribute('aria-checked', 'true');
    await act(async () => { fireEvent.keyDown(menu, { key: 'Escape' }); });
    const call = await create();
    expect(call[4]).toBeUndefined();
  });

  it('picking another worktree from the keyboard sends it with Create task', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    render(<ChatWidgetView widget={widget} />);
    const menu = await openMenu();
    const badge = within(menu).getByRole('menuitemradio', { name: /fix-badge/ });
    badge.focus();
    await act(async () => { fireEvent.keyDown(badge, { key: 'Enter' }); });
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(screen.getByTestId('work-in-line')).toHaveTextContent('fix-badge');
    const call = await create();
    expect(call[4]).toEqual({ path: BADGE });
  });

  it('picking the project folder sends no place', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    render(<ChatWidgetView widget={widget} />);
    const menu = await openMenu();
    await act(async () => { fireEvent.click(within(menu).getByRole('menuitemradio', { name: /Project folder/ })); });
    const call = await create();
    expect(call[4]).toBeUndefined();
  });

  it('a long worktree name is cut with an ellipsis and its uncommitted changes are named', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    render(<ChatWidgetView widget={widget} />);
    const menu = await openMenu();
    const long = within(menu).getByRole('menuitemradio', { name: new RegExp(LONG) });
    expect(within(long).getByText(LONG)).toHaveClass('truncate');
    expect(long).toHaveTextContent('Uncommitted changes');
  });

  it('when the worktrees cannot be read, Create task still works where the chat is', async () => {
    worktrees.mockRejectedValue(new Error('git failed'));
    render(<ChatWidgetView widget={widget} />);
    await waitFor(() => expect(worktrees).toHaveBeenCalled());
    const call = await create();
    expect(call[4]).toBeUndefined();
  });
});
