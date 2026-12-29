/**
 * "Provider default" and "set to an empty string" are two values: the first leaves the
 * setting out of the file, the second writes one that a CLI may read as a
 * choice of its own.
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
      id: 'permissions',
      label: 'Permissions',
      groups: [
        {
          id: 'mode',
          title: 'Mode',
          settings: [
            {
              key: 'agentMode',
              label: 'Starting mode',
              description: 'Permission mode used for new chats',
              control: { kind: 'choice', choices: [{ value: '', label: 'Default' }, { value: 'plan', label: 'Plan mode' }] },
            },
          ],
        },
      ],
    },
  ],
};

let file: Record<string, unknown>;
let patches: unknown[];

beforeEach(() => {
  patches = [];
  vi.stubGlobal('fetch', async (_url: string, init?: { body?: string }) => {
    const body = JSON.parse(init?.body ?? '{}') as { type: string; patch?: Record<string, unknown> };
    if (body.type === 'provider-settings.write') {
      patches.push(body.patch);
      for (const [key, value] of Object.entries(body.patch ?? {})) {
        if (value === null) delete file[key];
        else file[key] = value;
      }
    }
    return new Response(JSON.stringify({ files: [{ layer: 'user', path: '/settings.json', exists: true, writable: true, value: file }] }), { status: 200 });
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

async function shown() {
  render(<ProviderSettingsPanel provider="made-up" schema={schema} scope={{ kind: 'account', profileId: 'system' }} page="permissions" layer="user" />);
  return screen.findByRole('combobox', { name: 'Starting mode' });
}

async function pick(name: string) {
  fireEvent.keyDown(screen.getByRole('combobox', { name: 'Starting mode' }), { key: 'Enter' });
  fireEvent.click(await screen.findByRole('option', { name }));
}

it('shows an empty string as the choice it stands for, and its absence as not set', async () => {
  file = { agentMode: '' };
  expect(await shown()).toHaveTextContent(/^Default$/);
  cleanup();
  file = {};
  expect(await shown()).toHaveTextContent('Provider default');
});

it('writes the empty string, and takes the setting out when it is not set', async () => {
  file = {};
  await shown();
  await pick('Default');
  await waitFor(() => expect(patches).toEqual([{ agentMode: '' }]));
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Starting mode' })).toHaveTextContent(/^Default$/));
  await pick('Provider default');
  await waitFor(() => expect(patches).toEqual([{ agentMode: '' }, { agentMode: null }]));
});
