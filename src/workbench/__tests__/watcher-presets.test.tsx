/**
 * The watcher presets editor: a built-in shows its prompt and triggers, a
 * change saves a copy that the list marks Edited and Reset to default brings
 * the built-in back; a new preset gets an id made from its name.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { idFor, sourceLabel, WatcherPresetsDialog, type WatcherPreset } from '@/workbench/watcher-presets';

const SCRIBE: WatcherPreset = {
  id: 'scribe',
  name: 'Scribe',
  prompt: 'You are the scribe.',
  scope: 'tree',
  triggers: { events: ['turn-end', 'compaction'], intervalSeconds: 600, toolCalls: 30 },
  builtIn: true,
  savedIn: null,
  replaces: null,
};

// A stand-in for the app's watchers route: keeps saved presets the way the
// server does, a saved one replacing the built-in with the same id.
let saved: Record<string, WatcherPreset> = {};

function offered(): WatcherPreset[] {
  const own = saved.scribe;
  const list = [own ? { ...own, replaces: SCRIBE } : SCRIBE];
  return [...list, ...Object.values(saved).filter((p) => p.id !== 'scribe').map((p) => ({ ...p, replaces: null }))];
}

vi.mock('@/lib/api', () => ({
  request: async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    if (ask.action === 'preset.save') {
      saved[ask.preset.id] = { ...ask.preset, builtIn: false, savedIn: ask.scope };
    } else if (ask.action === 'preset.delete') {
      delete saved[ask.id];
    }
    return new Response(JSON.stringify({ ok: true, presets: offered() }), { status: 200 });
  },
}));

beforeEach(() => {
  saved = {};
});
afterEach(cleanup);

async function opened() {
  render(<WatcherPresetsDialog sessionId="chat" open onOpenChange={() => undefined} />);
  const dialog = await screen.findByRole('dialog', { name: 'Watcher presets' });
  await waitFor(() => expect((within(dialog).getByLabelText('Prompt') as HTMLTextAreaElement).value).toBe('You are the scribe.'));
  return dialog;
}

it('shows a built-in preset with its prompt and triggers', async () => {
  const dialog = await opened();
  expect(within(dialog).getByRole('button', { name: /Scribe/ }).textContent).toContain('Built in');
  expect(within(dialog).getByLabelText('A turn ends').getAttribute('data-state')).toBe('checked');
  expect(within(dialog).getByLabelText('A worker reports').getAttribute('data-state')).toBe('unchecked');
  expect((within(dialog).getByLabelText('Every N minutes') as HTMLInputElement).value).toBe('10');
  expect((within(dialog).getByLabelText('After N tool calls') as HTMLInputElement).value).toBe('30');
});

it('saves a change as an edited copy and resets it to the default', async () => {
  const dialog = await opened();
  fireEvent.change(within(dialog).getByLabelText('Prompt'), { target: { value: 'Only benchmarks.' } });
  fireEvent.change(within(dialog).getByLabelText('Every N minutes'), { target: { value: '5' } });
  fireEvent.click(within(dialog).getByLabelText('The chat compacts'));
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(within(dialog).getByRole('button', { name: /Scribe/ }).textContent).toContain('Edited'));
  expect(saved.scribe.triggers).toEqual({ events: ['turn-end'], intervalSeconds: 300, toolCalls: 30 });
  expect(saved.scribe.prompt).toBe('Only benchmarks.');

  fireEvent.click(within(dialog).getByRole('button', { name: 'Reset to default' }));
  await waitFor(() => expect((within(dialog).getByLabelText('Prompt') as HTMLTextAreaElement).value).toBe('You are the scribe.'));
  expect(within(dialog).getByRole('button', { name: /Scribe/ }).textContent).toContain('Built in');
});

it('refuses to save a preset without a prompt', async () => {
  const dialog = await opened();
  fireEvent.click(within(dialog).getByRole('button', { name: 'New preset' }));
  fireEvent.change(within(dialog).getByLabelText('Name'), { target: { value: 'API guard' } });
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }));
  expect((await within(dialog).findByRole('alert')).textContent).toBe('Enter a prompt.');
  expect(saved).toEqual({});
});

it('makes a free id from the name', () => {
  expect(idFor('API guard', [])).toBe('api-guard');
  expect(idFor('API guard', ['api-guard', 'api-guard-2'])).toBe('api-guard-3');
  expect(idFor('!!!', [])).toBe('watcher');
});

it('says where a preset comes from', () => {
  expect(sourceLabel(SCRIBE)).toBe('Built in');
  expect(sourceLabel({ ...SCRIBE, savedIn: 'project', replaces: SCRIBE })).toBe('Edited');
  expect(sourceLabel({ ...SCRIBE, savedIn: 'install' })).toBe('All projects');
  expect(sourceLabel({ ...SCRIBE, savedIn: 'project' })).toBe('This project');
});
