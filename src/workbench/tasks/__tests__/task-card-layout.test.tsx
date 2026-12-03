/**
 * The task card's layout: a summary strip and the user's buttons first, then
 * what to look at, the result, one checklist and the commits. The same card is
 * folded in a chat and open in the Tasks tab.
 */
import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import { blocked, inProgress, proposal, review } from '@/workbench/tasks/__tests__/card-states';
import { TaskCard } from '@/workbench/tasks/task-card';

vi.mock('@/workbench/live', async (original) => ({
  ...(await original<typeof import('@/workbench/live')>()),
  useLiveSessions: () => [],
}));
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  usePathname: () => '/project',
}));

const before = (a: Element, b: Element) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe('the open card', () => {
  it('summary strip: counts checks, commits and flags in one strip', () => {
    render(<TaskCard task={review} />);
    const strip = screen.getByTestId('task-summary');
    expect(within(strip).getByTestId('task-summary-checks')).toHaveTextContent('6 of 6 met');
    expect(within(strip).getByTestId('task-summary-commits')).toHaveTextContent('3');
    expect(within(strip).getByTestId('task-summary-commits')).toHaveTextContent('Merged');
    expect(within(strip).getByTestId('task-summary-flags')).toHaveTextContent('4 flags');
  });

  it('summary strip: shows progress while in progress', () => {
    render(<TaskCard task={inProgress} />);
    const bar = within(screen.getByTestId('task-summary')).getByRole('progressbar', { name: 'Checks met' });
    expect(bar).toHaveAttribute('aria-valuenow', '3');
    expect(bar).toHaveAttribute('aria-valuemax', '6');
  });

  it('actions first: Approve and Reopen come before the result', () => {
    render(<TaskCard task={review} />);
    const approve = screen.getByRole('button', { name: 'Approve' });
    expect(screen.getByRole('button', { name: 'Reopen' })).toBeVisible();
    expect(before(approve, screen.getByTestId('task-result'))).toBe(true);
    expect(before(screen.getByTestId('task-summary'), approve)).toBe(true);
  });

  it('flags grouped: changed check files are one group listing each file', () => {
    render(<TaskCard task={review} />);
    const group = screen.getByTestId('task-flag-group');
    expect(group).toHaveAttribute('data-kind', 'check-file-changed');
    expect(within(group).getByText('4 check files changed after you approved the checks')).toBeVisible();
    expect(within(group).getAllByTestId('task-check-flag').map((row) => row.textContent)).toEqual([
      'server/src/workbench/store.rs', 'server/src/routes/git_watch.rs', 'src/workbench/workers-section.tsx', 'src/workbench/notifications.ts',
    ]);
    expect(screen.queryByText(/^Check file changed/)).toBeNull();
    expect(before(screen.getByRole('button', { name: 'Approve' }), group)).toBe(true);
    expect(before(group, screen.getByTestId('task-result'))).toBe(true);
  });

  it('type reasons: the type badge holds why this type, not a fold', () => {
    render(<TaskCard task={review} />);
    expect(screen.queryByText('Why this type')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Optimization: why this type' }));
    expect(screen.getByText('Nothing is wrong; it is slow.')).toBeInTheDocument();
  });

  it('long why: is cut to two lines with More to show it all', () => {
    render(<TaskCard task={blocked} />);
    const why = screen.getByTestId('task-why');
    expect(why).toHaveClass('line-clamp-2');
    const more = within(why.parentElement!).getByRole('button', { name: 'More' });
    expect(more).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(more);
    expect(why).not.toHaveClass('line-clamp-2');
    expect(within(why.parentElement!).getByRole('button', { name: 'Less' })).toHaveAttribute('aria-expanded', 'true');
  });

  it('result table: shows each target before and after, above the checklist', () => {
    render(<TaskCard task={review} />);
    const result = screen.getByTestId('task-result');
    const row = within(result).getByRole('row', { name: /Pages read to open an old chat/ });
    expect(row).toHaveTextContent('320');
    expect(row).toHaveTextContent('12');
    expect(before(result, screen.getByTestId('task-plan-items'))).toBe(true);
  });

  it('one checklist: every item is listed open with a dot per check, and no Plan fold', () => {
    render(<TaskCard task={review} />);
    const items = within(screen.getByTestId('task-plan-items')).getAllByTestId('task-plan-item');
    expect(items).toHaveLength(6);
    expect(items.map((item) => item.getAttribute('data-met'))).toEqual(['yes', 'yes', 'yes', 'yes', 'yes', 'yes']);
    expect(within(items[5]!).getAllByTestId('task-check-dot')).toHaveLength(3);
    expect(screen.queryByRole('button', { name: /^Plan/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Show all/ })).toBeNull();
  });

  it('commits: listed in their own section', () => {
    render(<TaskCard task={review} />);
    const commits = screen.getByTestId('task-commits');
    expect(within(commits).getAllByTestId('task-commit').map((c) => c.textContent)).toEqual(['d98adb78', '036d77c9', 'f8f11e11']);
    expect(before(screen.getByTestId('task-plan-items'), commits)).toBe(true);
  });
});

describe('the card in a chat', () => {
  it('chat review: folded card shows the strip and the user buttons', () => {
    render(<ChatWidgetView widget={{ type: 'task', event: 'create', task: review }} />);
    const card = screen.getByTestId('task-card');
    expect(card).toHaveAttribute('data-compact', 'yes');
    expect(within(card).getByTestId('task-summary-checks')).toHaveTextContent('6 of 6 met');
    expect(within(card).getByTestId('task-summary-flags')).toHaveTextContent('4 flags');
    expect(within(card).getByRole('button', { name: 'Approve' })).toBeVisible();
    expect(within(card).getByRole('button', { name: 'Reopen' })).toBeVisible();
  });

  it('chat proposal: counts the plan and offers the four answers', () => {
    render(<ChatWidgetView widget={{ type: 'task', event: 'propose', proposal }} />);
    expect(screen.getByTestId('task-summary')).toHaveTextContent('6 items · 8 checks');
    for (const name of ['Create task', 'Work without a task', 'Request changes', 'Cancel']) expect(screen.getByRole('button', { name })).toBeVisible();
  });
});
