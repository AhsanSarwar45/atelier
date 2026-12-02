/**
 * The owner's switch for the whole tasks system (tasks, proposals, grids):
 * on or off for the app, and per project either the app's choice or its own.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** What the app's server holds; the switch reads and writes it over HTTP. */
let stored: { install: boolean; project: boolean | null };
let asked: string[];

beforeEach(() => {
  stored = { install: true, project: null };
  asked = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string | URL, init?: RequestInit) => {
    const address = String(url);
    if (!address.includes('/api/workbench/tasks-switch')) return new Response('[]', { status: 200 });
    asked.push(`${init?.method ?? 'GET'} ${address}`);
    if (init?.method === 'PUT') {
      const body = JSON.parse(String(init.body)) as { scope: string; enabled: boolean | null };
      if (body.scope === 'install') stored.install = body.enabled ?? true;
      else stored.project = body.enabled;
    }
    return Response.json({ ...stored, enabled: stored.project ?? stored.install });
  }));
});
afterEach(() => vi.unstubAllGlobals());

describe('the Use tasks switch', () => {
  it('turns tasks off for the whole app', async () => {
    const { TasksSwitch } = await import('@/components/settings/tasks-switch');
    render(<TasksSwitch />);
    const toggle = await screen.findByRole('switch', { name: 'Use tasks' });
    await waitFor(() => expect(toggle).toBeChecked());
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(stored.install).toBe(false);
  });

  it('lets a project follow the app, or turn tasks on or off for itself', async () => {
    stored.install = false;
    const { TasksSwitch } = await import('@/components/settings/tasks-switch');
    render(<TasksSwitch projectId="p1" />);
    const select = await screen.findByRole('combobox', { name: 'Use tasks' });
    await waitFor(() => expect(select).toHaveTextContent('Same as app (Off)'));
    fireEvent.click(select);
    fireEvent.click(await screen.findByRole('option', { name: 'On' }));
    await waitFor(() => expect(screen.getByRole('combobox', { name: 'Use tasks' })).toHaveTextContent('On'));
    expect(stored.project).toBe(true);
    expect(asked.some((one) => one.startsWith('PUT') && one.includes('project=p1'))).toBe(true);
  });
});
