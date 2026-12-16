/**
 * Settings > Watchers: the presets are listed like workflows, and one opens in
 * an editor of settings rows. A built-in shows its prompt and triggers; a
 * change saves this screen's own copy, listed as Edited (Reset to default is
 * proved end to end in tests/e2e/watcher-presets.spec.ts). App settings save for every project; a project's
 * settings, for the project.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { kindOf, runsSummary, sourceOf, WatcherPresetsSettings, type WatcherPreset } from '@/components/settings/watcher-presets-settings';

const SCRIBE: WatcherPreset = {
  id: 'scribe',
  name: 'Scribe',
  prompt: 'You are the scribe.',
  scope: 'tree',
  kind: 'scribe',
  triggers: { events: ['compaction', 'stopped'], intervalSeconds: 600, toolCalls: 0, cooldownSeconds: 300, reportWaitSeconds: 0 },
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

/** The section with its open item stored in local state; a screen stores it in the URL. */
async function shown(projectId?: string) {
  render(<WatcherPresetsSettings projectId={projectId} />);
  await screen.findByTestId('watcher-preset-row-scribe');
}

async function openScribe() {
  fireEvent.click(screen.getByRole('button', { name: /Scribe/ }));
  const prompt = (await screen.findByLabelText('Prompt')) as HTMLTextAreaElement;
  return prompt;
}

it('lists each preset with its kind, when it runs, and where it comes from', async () => {
  await shown('p1');
  const row = screen.getByTestId('watcher-preset-row-scribe');
  expect(row.textContent).toContain('Built in');
  expect(row.textContent).toContain('Scribe · compaction · chat stopped · every 10 min');
});

it('opens a built-in with its prompt, kind and own events and timer in settings rows', async () => {
  await shown('p1');
  const prompt = await openScribe();
  expect(prompt.value).toBe('You are the scribe.');
  expect(screen.getByRole('radio', { name: 'Scribe' }).getAttribute('data-state')).toBe('on');
  expect(screen.getByLabelText('When a turn ends').getAttribute('data-state')).toBe('unchecked');
  expect(screen.getByLabelText('When a compaction starts').getAttribute('data-state')).toBe('checked');
  expect(screen.getByLabelText('When the chat stops').getAttribute('data-state')).toBe('checked');
  expect((screen.getByLabelText('Every') as HTMLInputElement).value).toBe('10');
  expect((screen.getByLabelText('After') as HTMLInputElement).value).toBe('0');
  expect(screen.getByLabelText('Watch workers').getAttribute('data-state')).toBe('checked');
});

it('saves a change for the project, and lists it as Edited', async () => {
  await shown('p1');
  const prompt = await openScribe();
  fireEvent.change(prompt, { target: { value: 'Only benchmarks.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved.scribe.savedIn).toBe('project');
  expect(saved.scribe.kind).toBe('scribe');
  expect(saved.scribe.triggers).toEqual({ events: ['compaction', 'stopped'], intervalSeconds: 600, toolCalls: 0, cooldownSeconds: 300, reportWaitSeconds: 0 });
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

it('makes a new preset a guard that sends every kind of note, with the default cooldown', async () => {
  await shown('p1');
  fireEvent.click(screen.getByRole('button', { name: 'New preset' }));
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'API guard' } });
  fireEvent.change(screen.getByLabelText('Prompt'), { target: { value: 'Flag API changes.' } });
  expect(screen.queryByLabelText('Ledger entries')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved['api-guard'].kind).toBe('guard');
  expect(saved['api-guard'].returns).toEqual(['warnings', 'drift', 'concerns', 'asks']);
  expect(saved['api-guard'].triggers.cooldownSeconds).toBe(180);
});

it('saves a preset turned into a scribe, with ledger entries to send back', async () => {
  await shown('p1');
  fireEvent.click(screen.getByRole('button', { name: 'New preset' }));
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'Notes keeper' } });
  fireEvent.change(screen.getByLabelText('Prompt'), { target: { value: 'Record benchmarks.' } });
  fireEvent.click(screen.getByRole('radio', { name: 'Scribe' }));
  expect(screen.getByLabelText('Ledger entries').getAttribute('data-state')).toBe('checked');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved['notes-keeper'].kind).toBe('scribe');
  expect(saved['notes-keeper'].returns).toContain('entries');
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

it('summarises when each kind runs, and reads a kind a preset does not say', () => {
  expect(runsSummary('guard', { events: ['turn-end', 'worker-report'], toolCalls: 30 })).toBe('Guard · turn end · worker report · every 5 min · every 30 tool calls');
  expect(runsSummary('guard', { events: ['turn-end'], intervalSeconds: 0 })).toBe('Guard · turn end');
  expect(kindOf({ returns: ['entries', 'asks'] })).toBe('scribe');
  expect(kindOf({ returns: ['concerns'] })).toBe('guard');
  expect(sourceOf({ ...SCRIBE, savedIn: 'install' }, 'project').label).toBe('All projects');
  expect(sourceOf({ ...SCRIBE, savedIn: 'install', replaces: SCRIBE }, 'install').label).toBe('Edited');
  expect(sourceOf({ ...SCRIBE, savedIn: 'project' }, 'project').label).toBe('Custom');
});
