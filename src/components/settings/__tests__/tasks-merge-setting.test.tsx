/**
 * The Require merge task setting: off by default; when on, a task with
 * commits is done only once they are in the target branch. On or off for the
 * app, and per project either the app's choice or its own, with a branch
 * name for each scope.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Scoped<T> = { install: T; project: T | null };
let merge: Scoped<boolean>;
let branch: Scoped<string | null>;

const state = () => ({
  install: true, project: null, enabled: true,
  approval: { install: true, project: null, enabled: true },
  merge: { ...merge, enabled: merge.project ?? merge.install },
  mergeBranch: { ...branch, branch: branch.project ?? branch.install },
});

beforeEach(() => {
  merge = { install: false, project: null };
  branch = { install: null, project: null };
  vi.stubGlobal('fetch', vi.fn(async (url: string | URL, init?: RequestInit) => {
    const address = String(url);
    if (!address.includes('/api/workbench/tasks-switch')) return new Response('[]', { status: 200 });
    if (init?.method === 'PUT') {
      const body = JSON.parse(String(init.body)) as { scope: 'install' | 'project'; setting?: string; enabled?: boolean | null; branch?: string | null };
      if (body.setting === 'merge' && body.scope === 'install') merge.install = body.enabled ?? false;
      if (body.setting === 'merge' && body.scope === 'project') merge.project = body.enabled ?? null;
      if (body.setting === 'mergeBranch') branch[body.scope] = body.branch ?? null;
    }
    return Response.json(state());
  }));
});
afterEach(() => vi.unstubAllGlobals());

describe('the Require merge setting', () => {
  it('is off by default and, turned on for the app, takes a target branch', async () => {
    const { TasksSwitch } = await import('@/components/settings/tasks-switch');
    render(<TasksSwitch />);
    const toggle = await screen.findByRole('switch', { name: 'Require merge' });
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(screen.queryByRole('textbox', { name: 'Target branch' })).toBeNull();

    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(merge.install).toBe(true);

    const field = await screen.findByRole('textbox', { name: 'Target branch' });
    fireEvent.change(field, { target: { value: 'main' } });
    fireEvent.blur(field);
    await waitFor(() => expect(branch.install).toBe('main'));
  });

  it('lets a project follow the app or keep its own choice and branch', async () => {
    merge.install = true;
    branch.install = 'main';
    const { TasksSwitch } = await import('@/components/settings/tasks-switch');
    render(<TasksSwitch projectId="p1" />);
    const select = await screen.findByRole('combobox', { name: 'Require merge' });
    await waitFor(() => expect(select).toHaveTextContent('Same as app (On)'));
    const field = await screen.findByRole('textbox', { name: 'Target branch' });
    expect(field).toHaveAttribute('placeholder', 'main');

    fireEvent.change(field, { target: { value: 'release' } });
    fireEvent.keyDown(field, { key: 'Enter' });
    await waitFor(() => expect(branch.project).toBe('release'));

    fireEvent.click(select);
    fireEvent.click(await screen.findByRole('option', { name: 'Off' }));
    await waitFor(() => expect(merge.project).toBe(false));
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Target branch' })).toBeNull());
  });
});
