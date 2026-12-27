/**
 * Settings > Plugins. Every provider has the tab in a project as well as on
 * an account. Codex plugins belong to the account, so a project shows them
 * as fixed rows that point to the account's settings. While Codex fetches its
 * remote plugin catalogue the list is drawn at once, says the catalogue is
 * being updated, and asks again until the fetch is done. The app's command
 * route is the only boundary stood in for.
 */
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { providerTabs } from '@/components/settings/provider-section';
import { providerList } from '@/workbench/provider-list';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }), usePathname: () => '/', useSearchParams: () => new URLSearchParams() }));

const plugin = (id: string, enabled = true) => ({
  id,
  name: id.split('@')[0],
  path: `/x/${id}`,
  enabled,
  marketplace: id.split('@')[1],
  source: 'user',
  removable: false,
});

let answers: Record<string, unknown>[] = [];
let asks: Record<string, unknown>[] = [];

vi.mock('@/lib/api', () => ({
  request: async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    asks.push(ask);
    const answer = answers.length > 1 ? answers.shift() : answers[0];
    return new Response(JSON.stringify(answer), { status: 200 });
  },
}));

beforeEach(() => {
  asks = [];
  answers = [];
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it('every provider with plugins has a Plugins tab in a project', () => {
  const schema = { layers: [], writes: { account: [], project: [] }, pages: [] };
  const { providers } = providerList();
  const tabbed = providers.filter((one) => providerTabs(one, schema, 'project').some((t) => t.id === 'plugins'));
  expect(tabbed.map((one) => one.provider)).toEqual(providers.filter((one) => one.can.plugins === true).map((one) => one.provider));
  expect(tabbed.length).toBeGreaterThan(1);
});

it("a project's Codex plugins are the account's, shown fixed with the way to the account", async () => {
  answers = [{ kinds: [{ kind: 'plugins', label: 'Plugins', items: [plugin('notes@local', false), plugin('visualize@remote')] }], fixed: true }];
  render(<ExtensionsPanel provider="codex" scope={{ kind: 'project', projectPath: '/repo' }} />);
  await screen.findByTestId('extension-plugins-notes@local');
  expect(asks[0]).toMatchObject({ type: 'extensions.list', provider: 'codex', scope: 'project', projectPath: '/repo' });
  expect(screen.queryByTestId('plugin-enabled-notes@local')).toBeNull();
  expect(screen.queryByTestId('plugin-install')).toBeNull();
  expect(screen.queryByTestId('marketplace-add')).toBeNull();
  expect(screen.getByRole('link', { name: /account/i }).getAttribute('href')).toMatch(/settings/);
});

it('a plugin list drawn while the catalogue is fetched says so and asks again until it is done', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  answers = [
    { kinds: [{ kind: 'plugins', label: 'Plugins', items: [plugin('notes@local')] }], refreshing: true },
    { kinds: [{ kind: 'plugins', label: 'Plugins', items: [plugin('notes@local'), plugin('visualize@remote')] }], refreshing: false },
  ];
  render(<ExtensionsPanel provider="codex" scope={{ kind: 'account' }} />);
  await screen.findByTestId('extension-plugins-notes@local');
  expect(screen.getByTestId('plugin-catalogue-refreshing')).toBeTruthy();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(6_000);
  });
  await waitFor(() => expect(screen.getByTestId('extension-plugins-visualize@remote')).toBeTruthy());
  expect(screen.queryByTestId('plugin-catalogue-refreshing')).toBeNull();
  expect(asks.filter((a) => a.type === 'extensions.list').length).toBe(2);
});
