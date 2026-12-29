/**
 * The one picker of an agent: a field left unset names what is used instead,
 * and a new provider starts without the last one's account, model and effort.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { AgentPicker, type AgentValue } from '@/components/settings/agent-picker';

const PROVIDERS = [{ value: 'one', label: 'One' }, { value: 'two', label: 'Two' }];
const UNSET: AgentValue = { provider: null, profile: null, model: null, effort: null };

beforeEach(() => {
  vi.stubGlobal('fetch', async (_url: string, init?: { body?: string }) => {
    const { type } = JSON.parse(init?.body ?? '{}') as { type?: string };
    const answers: Record<string, unknown> = {
      'providers.list': { providers: [] },
      'provider.models': { models: [{ value: 'big', displayName: 'Big' }], efforts: [{ value: 'high', displayName: 'High' }] },
      'provider-defaults.read': { model: null, effort: 'high', permissionMode: null, defaultModel: { value: 'big', displayName: 'Big' } },
    };
    return new Response(JSON.stringify(answers[type ?? ''] ?? {}), { status: 200 });
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const draw = (value: AgentValue, onChange = vi.fn()) => {
  render(<AgentPicker id="work" name="Work" value={value} onChange={onChange} providers={PROVIDERS} unset="Automatic (One)" />);
  return onChange;
};
async function pick(field: string, choice: string) {
  fireEvent.keyDown(screen.getByRole('combobox', { name: field }), { key: 'Enter' });
  fireEvent.click(await screen.findByRole('option', { name: choice }));
}

it('asks only for the provider until one is chosen', () => {
  draw(UNSET);
  expect(screen.getByRole('combobox', { name: 'Work provider' })).toHaveTextContent('Automatic (One)');
  expect(screen.getAllByRole('combobox')).toHaveLength(1);
});

it('names the account’s own model and effort when none is chosen', async () => {
  draw({ ...UNSET, provider: 'one' });
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Work model' })).toHaveTextContent('Provider default (Big)'));
  expect(screen.getByRole('combobox', { name: 'Work effort' })).toHaveTextContent('Provider default (High)');
});

it('unsets the account, model and effort with a new provider', async () => {
  const onChange = draw({ provider: 'one', profile: 'work', model: 'big', effort: 'high' });
  await pick('Work provider', 'Two');
  expect(onChange).toHaveBeenCalledWith({ ...UNSET, provider: 'two' });
});

it('still shows a model that is no longer offered', async () => {
  draw({ ...UNSET, provider: 'one', model: 'retired' });
  expect(screen.getByRole('combobox', { name: 'Work model' })).toHaveTextContent('retired');
});
