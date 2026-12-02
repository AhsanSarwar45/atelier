/**
 * Settings > Watchers: the presets are listed like workflows, and one opens in
 * an editor of settings rows. A built-in shows its prompt and triggers; a
 * change saves this screen's own copy, listed as Edited (Reset to default is
 * proved end to end in tests/e2e/watcher-presets.spec.ts). App settings save for every project; a project's
 * settings, for the project.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { sourceOf, triggerSummary, WatcherPresetsSettings, type WatcherPreset } from '@/components/settings/watcher-presets-settings';

const SCRIBE: WatcherPreset = {
  id: 'scribe',
  name: 'Scribe',
  prompt: 'You are the scribe.',
  scope: 'tree',
  triggers: { events: ['turn-end', 'compaction'], intervalSeconds: 600, toolCalls: 30, cooldownSeconds: 300 },
  returns: ['entries', 'asks'],
  builtIn: true,
  savedIn: null,
  replaces: null,
};

// A stand-in for the app's watchers route, keeping presets as the server does.
let saved: Record<string, WatcherPreset> = {};
let asks: Record<string, unknown>[] = [];

function offered(): WatcherPreset[] {
  const own = saved.scribe;
  return [own ? { ...own, replaces: SCRIBE } : SCRIBE, ...Object.values(saved).filter((p) => p.id !== 'scribe').map((p) => ({ ...p, replaces: null }))];
}

vi.mock('@/lib/api', () => ({
  request: async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    asks.push(ask);
    if (ask.action === 'preset.save') saved[ask.preset.id] = { ...ask.preset, builtIn: false, savedIn: ask.scope };
    if (ask.action === 'preset.delete') delete saved[ask.id];
    return new Response(JSON.stringify({ ok: true, presets: offered() }), { status: 200 });
  },
}));

beforeEach(() => {
  saved = {};
  asks = [];
});
afterEach(cleanup);

/** The section with its open item held in local state, as a screen holds it in the address. */
async function shown(projectId?: string) {
  render(<WatcherPresetsSettings projectId={projectId} />);
  await screen.findByTestId('watcher-preset-row-scribe');
}

async function openScribe() {
  fireEvent.click(screen.getByRole('button', { name: /Scribe/ }));
  const prompt = (await screen.findByLabelText('Prompt')) as HTMLTextAreaElement;
  return prompt;
}

it('lists each preset with its triggers and where it comes from', async () => {
  await shown('p1');
  const row = screen.getByTestId('watcher-preset-row-scribe');
  expect(row.textContent).toContain('Built in');
  expect(row.textContent).toContain('Turn end · compaction · every 10 min · after 30 tool calls');
});

it('opens a built-in with its prompt and triggers in settings rows', async () => {
  await shown('p1');
  const prompt = await openScribe();
  expect(prompt.value).toBe('You are the scribe.');
  expect(screen.getByLabelText('When a turn ends').getAttribute('data-state')).toBe('checked');
  expect(screen.getByLabelText('When a worker reports').getAttribute('data-state')).toBe('unchecked');
  expect((screen.getByLabelText('Every') as HTMLInputElement).value).toBe('10');
  expect((screen.getByLabelText('After') as HTMLInputElement).value).toBe('30');
  expect(screen.getByLabelText('Watch workers').getAttribute('data-state')).toBe('checked');
});

it('saves a change for the project, and lists it as Edited', async () => {
  await shown('p1');
  const prompt = await openScribe();
  fireEvent.change(prompt, { target: { value: 'Only benchmarks.' } });
  fireEvent.change(screen.getByLabelText('Every'), { target: { value: '5' } });
  fireEvent.click(screen.getByLabelText('When the chat compacts'));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved.scribe.savedIn).toBe('project');
  expect(saved.scribe.triggers).toEqual({ events: ['turn-end'], intervalSeconds: 300, toolCalls: 30, cooldownSeconds: 300 });
  expect(asks.find((a) => a.action === 'preset.save')?.projectId).toBe('p1');

  fireEvent.click(screen.getByTestId('back-to-list'));
  await waitFor(() => expect(screen.getByTestId('watcher-preset-row-scribe').textContent).toContain('Edited'));
});

it('shows and saves the cooldown and what the watcher sends back', async () => {
  await shown('p1');
  await openScribe();
  expect((screen.getByLabelText('Cooldown') as HTMLInputElement).value).toBe('5');
  expect(screen.getByLabelText('Ledger entries').getAttribute('data-state')).toBe('checked');
  expect(screen.getByLabelText('Questions').getAttribute('data-state')).toBe('checked');
  expect(screen.getByLabelText('Concerns').getAttribute('data-state')).toBe('unchecked');
  fireEvent.change(screen.getByLabelText('Cooldown'), { target: { value: '10' } });
  fireEvent.click(screen.getByLabelText('Concerns'));
  fireEvent.click(screen.getByLabelText('Questions'));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved.scribe.returns).toEqual(['entries', 'concerns']);
  expect(saved.scribe.triggers.cooldownSeconds).toBe(600);
});

it('refuses a watcher that sends nothing back', async () => {
  await shown('p1');
  await openScribe();
  fireEvent.click(screen.getByLabelText('Ledger entries'));
  fireEvent.click(screen.getByLabelText('Questions'));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Choose at least one thing the watcher sends back');
  expect(saved).toEqual({});
});

it('gives a new preset every kind of reply and the default cooldown', async () => {
  await shown('p1');
  fireEvent.click(screen.getByRole('button', { name: 'New preset' }));
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'API guard' } });
  fireEvent.change(screen.getByLabelText('Prompt'), { target: { value: 'Flag API changes.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved['api-guard'].returns).toEqual(['entries', 'warnings', 'drift', 'concerns', 'asks']);
  expect(saved['api-guard'].triggers.cooldownSeconds).toBe(180);
});

it('saves for every project from the app settings', async () => {
  await shown();
  const prompt = await openScribe();
  fireEvent.change(prompt, { target: { value: 'Everywhere.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved.scribe.savedIn).toBe('install');
  expect(asks.find((a) => a.action === 'preset.save')).not.toHaveProperty('projectId');
});

it('refuses to save a new preset without a prompt', async () => {
  await shown('p1');
  fireEvent.click(screen.getByRole('button', { name: 'New preset' }));
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'API guard' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Prompt is required');
  expect(saved).toEqual({});
});

it('summarises triggers and sources', () => {
  expect(triggerSummary({ events: [], intervalSeconds: 0, toolCalls: 0 })).toBe('Only when run by hand');
  expect(sourceOf({ ...SCRIBE, savedIn: 'install' }, 'project').label).toBe('All projects');
  expect(sourceOf({ ...SCRIBE, savedIn: 'install', replaces: SCRIBE }, 'install').label).toBe('Edited');
  expect(sourceOf({ ...SCRIBE, savedIn: 'project' }, 'project').label).toBe('Custom');
});
