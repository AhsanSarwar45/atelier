/**
 * A provider can keep a model and its effort in one value of its file. Both are
 * still two settings here, read and saved as the account's defaults.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { ProviderSchema } from '@/components/settings/provider-schema';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';

const schema: ProviderSchema = {
  layers: [{ id: 'user', name: 'Account' }],
  writes: { account: [{ layer: 'user', label: 'Account' }], project: [] },
  pages: [
    {
      id: 'defaults',
      label: 'Defaults',
      groups: [
        {
          id: 'model',
          title: 'Model',
          settings: [
            { key: 'model', label: 'Model', description: '', control: { kind: 'choice', choices: [], plus: 'models' }, default: 'model' },
            { key: 'effort', label: 'Effort', description: '', control: { kind: 'choice', choices: [], plus: 'efforts' }, default: 'effort' },
            {
              key: 'mode', label: 'Starting mode', description: '', default: 'permission',
              control: { kind: 'choice', choices: [{ value: 'ask', label: 'Ask' }, { value: 'never-ask', label: 'Never ask' }] },
            },
          ],
        },
      ],
    },
  ],
};
const models = [
  { value: 'big-4', displayName: 'Big' },
  { value: 'small-4', displayName: 'Small' },
];
const efforts = [
  { value: 'low', displayName: 'Low' },
  { value: 'high', displayName: 'High' },
];
const ofBig = [efforts[0]];

let saved: { model: string | null; effort: string | null; permissionMode?: string | null };
let written: unknown[];

beforeEach(() => {
  written = [];
  vi.stubGlobal('fetch', async (_url: string, init?: { body?: string }) => {
    const { type, kind, value, model } = JSON.parse(init?.body ?? '{}') as { type: string; kind: string; value: string | null; model?: string };
    if (type === 'provider.models') return new Response(JSON.stringify({ models, efforts: model === 'big-4' ? ofBig : efforts }));
    if (type === 'provider-settings.read') {
      return new Response(JSON.stringify({ files: [{ layer: 'user', path: '/s', exists: true, writable: true, value: { model: 'Big (Low)' } }] }));
    }
    if (type === 'provider-defaults.write') {
      written.push({ kind, value });
      if (kind === 'permission') saved.permissionMode = value;
      else if (kind === 'effort') saved.effort = value;
      else saved = value ? { model: models.find((row) => row.value === value)!.displayName, effort: 'high' } : { model: null, effort: null };
    }
    const row = models.find((model) => model.displayName === saved.model) ?? models[0];
    return new Response(JSON.stringify({ permissionMode: null, ...saved, defaultModel: { ...row, resolvedModel: row.value } }));
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const setting = (name: string) => screen.findByRole('combobox', { name });
const draw = () => render(<ProviderSettingsPanel provider="made-up" schema={schema} scope={{ kind: 'account', profileId: 'system' }} page="defaults" layer="user" />);

async function pick(name: string, choice: string) {
  fireEvent.keyDown(await setting(name), { key: 'Enter' });
  fireEvent.click(await screen.findByRole('option', { name: choice }));
}

it('shows the saved model and its effort by their names in the lists', async () => {
  saved = { model: 'Big', effort: 'low' };
  draw();
  await waitFor(async () => expect(await setting('Model')).toHaveTextContent('Big'));
  expect(await setting('Effort')).toHaveTextContent('Low');
});

it('shows nothing chosen as the provider default, and names the model that is', async () => {
  saved = { model: null, effort: null };
  draw();
  await waitFor(async () => expect(await setting('Model')).toHaveTextContent('Provider default (Big)'));
  expect(await setting('Effort')).toHaveTextContent('Provider default');
});

it('names a saved model the account no longer offers', async () => {
  saved = { model: 'Old', effort: null };
  draw();
  expect(await setting('Model')).toHaveTextContent('Old');
});

it('offers the efforts of the default model', async () => {
  saved = { model: 'Big', effort: 'low' };
  draw();
  const offered = async () => {
    fireEvent.keyDown(await setting('Effort'), { key: 'Enter' });
    const names = (await screen.findAllByRole('option')).map((option) => option.textContent);
    fireEvent.keyDown(screen.getByRole('listbox'), { key: 'Escape' });
    return names;
  };
  await waitFor(async () => expect(await offered()).toEqual(['Provider default', 'Low']));
  await pick('Model', 'Small');
  await waitFor(async () => expect(await offered()).toEqual(['Provider default', 'Low', 'High']));
});

it('saves a choice as the default, and takes it back', async () => {
  saved = { model: null, effort: null };
  draw();
  await pick('Model', 'Small');
  await waitFor(async () => expect(await setting('Effort')).toHaveTextContent('High'));
  expect(await setting('Model')).toHaveTextContent('Small');
  await pick('Model', 'Provider default');
  await waitFor(async () => expect(await setting('Effort')).toHaveTextContent('Provider default'));
  expect(written).toEqual([
    { kind: 'model', value: 'small-4' },
    { kind: 'model', value: null },
  ]);
});

it('shows and saves the permission mode of new chats', async () => {
  saved = { model: null, effort: null, permissionMode: 'never-ask' };
  draw();
  await waitFor(async () => expect(await setting('Starting mode')).toHaveTextContent('Never ask'));
  await pick('Starting mode', 'Ask');
  await waitFor(async () => expect(await setting('Starting mode')).toHaveTextContent('Ask'));
  await pick('Starting mode', 'Provider default');
  await waitFor(async () => expect(await setting('Starting mode')).toHaveTextContent('Provider default'));
  expect(written).toEqual([
    { kind: 'permission', value: 'ask' },
    { kind: 'permission', value: null },
  ]);
});
