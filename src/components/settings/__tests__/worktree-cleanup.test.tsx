import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { conflicts, TARGETS } from '@/workbench/storage-rules';
import { StorageSettings } from '@/workbench/storage-settings';

import { RunsList } from '../workflow-runs';
import { WorkflowEditor } from '../workflows-editor';
import { NEW_WORKFLOW, type Workflow } from '../workflows-settings';

const { storage } = vi.hoisted(() => ({
  storage: {
    usage: async () => null,
    largest: async () => [],
    archived: async () => [],
    rules: async () => ({
      rules: [{ id: 'w', delete: 'worktrees', enabled: true, amount: 7, unit: 'days', projectId: 'p' }],
    }),
    preview: async () => [{
      id: 'w', chats: 0, bytes: 0, items: 0,
      worktrees: [
        { path: '/repo/worktrees/ready', action: 'delete', reason: 'Workflow completed' },
        { path: '/repo/worktrees/still-in-use', action: 'keep', reason: 'Waiting for approval' },
      ],
    }],
  },
}));
vi.mock('@/lib/api', () => ({ request: async () => Response.json({ runs: [] }), storage }));
vi.mock('@/lib/db', () => ({ getProjects: async () => [{ id: 'p', name: 'Project' }] }));
vi.mock('@/workbench/live-wire', () => ({ onWorkbench: () => () => {}, onChanges: () => () => {} }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: async () => ({ profiles: [], providers: [] }) }));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const label = 'Delete worktree after completion';
const workflow = (id: string): Workflow => ({
  id, name: id, enabled: true, trigger: { kind: 'manual' }, setup: { branch: '{{item.branchName}}' }, stages: [],
});

async function editor(id: string, workflows: Workflow[], save: (list: Workflow[]) => Promise<void>) {
  const view = render(
    <WorkflowEditor id={id} workflows={workflows} commands={[]} projectId="p" projectPath="/repo"
      onSave={save} onSaved={() => {}} onBack={() => {}} />,
  );
  await act(async () => {});
  return view;
}

describe('Workflow cleanup', () => {
  it('enables deletion by default in a new workflow', async () => {
    await editor(NEW_WORKFLOW, [], async () => {});
    const control = screen.queryByRole('switch', { name: label });
    expect(control, 'Missing workflow cleanup switch').not.toBeNull();
    expect(control).toBeChecked();
  });

  it('saves the change for just the edited workflow', async () => {
    let saved = [workflow('ticket'), workflow('review')];
    const save = async (value: Workflow[]) => { saved = value; };
    const first = await editor('ticket', saved, save);
    const control = screen.queryByRole('switch', { name: label });
    expect(control, 'Missing workflow cleanup preference').not.toBeNull();
    expect(control).toBeChecked();
    fireEvent.click(control!);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saved[0]).not.toEqual(workflow('ticket')));
    first.unmount();
    const second = await editor('ticket', saved, save);
    expect(screen.getByRole('switch', { name: label })).not.toBeChecked();
    second.unmount();
    await editor('review', saved, save);
    expect(screen.getByRole('switch', { name: label })).toBeChecked();
  });

  it('lets the keyboard focus the named worktree control', async () => {
    await editor('ticket', [workflow('ticket')], async () => {});
    const control = screen.queryByRole('switch', { name: label });
    expect(control, 'No accessible worktree control').not.toBeNull();
    expect(control).toBeEnabled();
    control!.focus();
    expect(control).toHaveFocus();
    expect(control!.tabIndex).toBeGreaterThanOrEqual(0);
  });

  it('explains a retained worktree on a completed run', () => {
    const run = {
      id: 'r', workflow: 'review', item: { title: 'Release' }, stage: 'final', status: 'done' as const,
      cleanup: { action: 'keep' as const, reason: 'Another workflow is running', path: '/repo/worktrees/release' },
    };
    render(<RunsList runs={[run]} workflow={workflow('review')} projectId="p" onChanged={() => {}} />);
    expect(screen.getByTestId('workflow-run'), 'Missing cleanup reason').toHaveTextContent(run.cleanup.reason);
  });
});

describe('Storage cleanup', () => {
  it('offers Delete worktree as a separate action', () => {
    expect(TARGETS.map((target) => target.label), 'Missing worktree action').toContain('Delete worktree');
  });

  it('keeps rules for distinct workflow states independent of chat deletion', () => {
    const common = { enabled: true, amount: 7, unit: 'days' as const };
    const rules = [
      { ...common, id: 'chat', delete: 'chats' },
      { ...common, id: 'a', delete: 'worktrees', conditions: { workflowStates: ['done'] } },
      { ...common, id: 'b', delete: 'worktrees', conditions: { workflowStates: ['stopped'] } },
    ];
    expect(conflicts(rules as Parameters<typeof conflicts>[0]).size, 'Unrelated rules conflict').toBe(0);
  });

  it('shows the conditions in the existing rule editor', async () => {
    render(<StorageSettings tab="cleanup" />);
    const card = within(await screen.findByTestId('storage-rule'));
    for (const label of ['Workflow status', 'Task status', 'Chat activity', 'Git status', 'Shared worktrees']) {
      expect(card.queryByText(label), 'Missing cleanup condition ' + label).not.toBeNull();
      expect(card.getByText(label)).toBeVisible();
    }
    expect(card.getByLabelText('Age')).toHaveValue(7);
    expect(card.getByLabelText('Project')).toHaveTextContent('Project');
  });

  it('previews each worktree with its decision and reason', async () => {
    render(<StorageSettings tab="cleanup" />);
    const card = await screen.findByTestId('storage-rule');
    await waitFor(() => expect(card, 'Missing worktree preview').toHaveTextContent('/repo/worktrees/ready'));
    expect(card).toHaveTextContent('Workflow completed');
    expect(card).toHaveTextContent('/repo/worktrees/still-in-use');
    expect(card).toHaveTextContent('Waiting for approval');
  });

  it('keeps long paths available at phone and desktop widths', async () => {
    const path = '/repo/worktrees/' + 'long-branch-'.repeat(9) + 'review';
    vi.spyOn(storage, 'preview').mockResolvedValue([{
      id: 'w', chats: 0, bytes: 0, items: 0,
      worktrees: [{ path, action: 'keep', reason: 'Uncommitted changes' }],
    }]);
    for (const width of [375, 1440]) {
      vi.stubGlobal('innerWidth', width);
      const view = render(<StorageSettings tab="cleanup" />);
      const card = await screen.findByTestId('storage-rule');
      await waitFor(() => expect(card, 'Worktree path unavailable at ' + width).toHaveTextContent(path));
      view.unmount();
    }
  });

  it('shows a failed preview and prevents an uninformed deletion', async () => {
    vi.spyOn(storage, 'preview').mockRejectedValue(new Error('Could not read worktrees'));
    render(<StorageSettings tab="cleanup" />);
    const section = await screen.findByTestId('storage-rules');
    await waitFor(() => expect(section, 'Missing preview error').toHaveTextContent('Could not read worktrees'));
    expect(within(section).getByRole('button', { name: 'Run now' })).toBeDisabled();
  });
});
