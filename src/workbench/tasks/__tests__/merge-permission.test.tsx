import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import { makeTask } from '@/workbench/tasks/__tests__/fixtures';
import { TaskCard } from '@/workbench/tasks/task-card';
import { byNumber, LiveTasksContext } from '@/workbench/tasks/use-tasks';

vi.mock('@/workbench/live', async (original) => ({
  ...(await original<typeof import('@/workbench/live')>()),
  useLiveSessions: () => [],
}));
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  usePathname: () => '/project',
}));

const review = makeTask({
  status: 'review', title: 'Reload tools', number: 111,
  plan: { outcome: 'Reload tools', criteria: [] },
  result: { summary: 'Tools reload', commits: ['533c270b88'] },
});
const pending = {
  ...review, status: 'in_progress' as const, updatedAt: 2,
  mergePermission: { id: 'request-1', branch: 'main' },
};
const allowed = { ...pending, mergePermission: null, updatedAt: 3 };
const button = () => screen.queryByRole('button', { name: 'Allow merge' });

function showRequest() {
  return render(
    <LiveTasksContext.Provider value={byNumber([pending])}>
      <ChatWidgetView widget={{ type: 'task', event: 'done', task: review }} />
    </LiveTasksContext.Provider>,
  );
}

afterEach(() => vi.unstubAllGlobals());

it('offers Allow merge after task approval and sends one owner decision', async () => {
  const requests: unknown[] = [];
  vi.stubGlobal('fetch', async (_url: string, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    return Response.json({ task: body.action === 'approve' ? pending : allowed, widget: null });
  });
  render(<ChatWidgetView widget={{ type: 'task', event: 'done', task: review }} />);
  expect(button()).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
  await waitFor(() => expect(button(), 'No merge action after approval').not.toBeNull());
  expect(button()).toBeVisible();
  expect(requests).toHaveLength(1);
  fireEvent.click(button()!);
  await waitFor(() => expect(button()).toBeNull());
  expect(requests).toHaveLength(2);
  expect(requests[1]).toMatchObject({
    action: 'approve_merge', actor: 'owner', project: review.projectId, number: 111,
    payload: { requestId: 'request-1' },
  });
  expect(screen.queryByText('Reopened')).toBeNull();
});

it('keeps the merge action on the task detail after a refresh', () => {
  render(<TaskCard task={pending} />);
  expect(button(), 'Missing merge action in task detail').not.toBeNull();
  expect(button()).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
});

it('names the target and explains the uncommitted changes on the review card', () => {
  showRequest();
  const card = screen.getByTestId('task-event');
  expect(card, 'Missing uncommitted changes warning').toHaveTextContent(/uncommitted changes/i);
  expect(card).toHaveTextContent(/\bmain\b/);
  expect(card).not.toHaveTextContent('Reopened');
});

it('shows the pending merge action on a compact chat card without review', () => {
  const live = { ...pending, result: null };
  render(
    <LiveTasksContext.Provider value={byNumber([live])}>
      <ChatWidgetView widget={{ type: 'task', event: 'create', task: makeTask({ number: 111 }) }} />
    </LiveTasksContext.Provider>,
  );
  expect(button(), 'Missing merge action on the compact card').not.toBeNull();
  expect(button()).toBeVisible();
});

it('keeps merge permission available if the request fails', async () => {
  vi.stubGlobal('fetch', async () => Response.json({ error: 'Could not save permission' }, { status: 409 }));
  showRequest();
  expect(button(), 'Missing merge action for retry').not.toBeNull();
  expect(button()).toBeVisible();
  fireEvent.click(button()!);
  expect(await screen.findByText(/Could not save permission/)).toBeVisible();
  expect(button()).toBeEnabled();
});

it('provides a keyboard accessible native merge button', () => {
  showRequest();
  const control = button();
  expect(control, 'Missing native merge button').toBeInstanceOf(HTMLButtonElement);
  control!.focus();
  expect(control).toHaveFocus();
  expect(control!.tabIndex).toBeGreaterThanOrEqual(0);
  expect(control).toHaveAccessibleName('Allow merge');
});
