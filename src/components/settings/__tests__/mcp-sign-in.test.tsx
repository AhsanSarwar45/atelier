import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';

import { McpServersPanel } from '@/components/settings/mcp-servers-panel';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));
vi.mock('@/workbench/providers', async (original) => ({ ...(await original<object>()), useProviderName: () => 'Made Up' }));
vi.mock('@/workbench/provider-cannot', () => ({ ProviderCannot: () => null }));

const PAGE = 'https://sign-in.example/authorize';
const server = (actions: string[], auth?: string) => ({
  id: 'notes', name: 'notes', source: 'user', from: 'Account', actions, path: '', enabled: true, transport: 'http', url: 'https://notes.example.com/mcp', config: {}, auth,
});
const list = (...servers: unknown[]) => ({ servers, places: [], elsewhere: [] });

const NO_CONNECTORS = { connectors: [], services: [], accounts: [], projects: [], importable: 0 };

/** What the server answers to each command. */
let answers: Record<string, () => Promise<unknown>>;
const about = { provider: 'made-up', scope: 'account', profileId: 'work', id: 'notes' };
const calls = (type: string) => sent.mock.calls.map(([command]) => command).filter((command) => command.type === type);

beforeEach(() => {
  vi.spyOn(window, 'open').mockReturnValue(null);
  answers = {
    'connectors.list': async () => NO_CONNECTORS,
    'connectors.own': async () => ({ servers: {} }),
    'mcp.list': async () => list(server(['signIn'], 'notSignedIn')),
    'mcp.login': async () => ({ started: true, url: PAGE, asksForCode: true }),
    'mcp.login.code': async () => list(server(['signOut'], 'signedIn')),
    'mcp.login.cancel': async () => ({}),
  };
  sent.mockReset().mockImplementation((command: { type: string }) => answers[command.type]());
});

async function signingIn() {
  render(<McpServersPanel provider={'made-up'} profileId="work" />);
  fireEvent.click(await screen.findByTestId('mcp-login-notes'));
  return within(await screen.findByRole('dialog', { name: 'Sign in to notes' }));
}

it('a server that hands out a code is signed in to in a dialog', async () => {
  const dialog = await signingIn();
  expect(dialog.getByRole('link', { name: /Open the sign-in page/ }).getAttribute('href')).toBe(PAGE);
  const field = dialog.getByLabelText<HTMLInputElement>('Sign-in code');
  fireEvent.change(field, { target: { value: 'my-code' } });

  let answer: (listed: unknown) => void = () => {};
  answers['mcp.login.code'] = () => new Promise((resolve) => (answer = resolve));
  fireEvent.click(dialog.getByRole('button', { name: /Submit/ }));
  await waitFor(() => expect(dialog.getByRole('status').textContent).toContain('Signing in…'));
  expect([field.value, field.disabled]).toEqual(['my-code', true]);
  answer(list(server(['signOut'], 'signedIn')));

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(calls('mcp.login.code')).toEqual([{ type: 'mcp.login.code', ...about, code: 'my-code' }]);
  expect(screen.getByTestId('mcp-auth-notes').textContent).toBe('Signed in');
  expect(calls('mcp.login.cancel')).toEqual([]);
});

it('a refused code can be corrected', async () => {
  const dialog = await signingIn();
  answers['mcp.login.code'] = () => Promise.reject(new Error('The code was refused: invalid_grant'));
  fireEvent.change(dialog.getByLabelText('Sign-in code'), { target: { value: 'wrong' } });
  fireEvent.click(dialog.getByRole('button', { name: /Submit/ }));
  await waitFor(() => expect(dialog.getByRole('alert').textContent).toBe('The code was refused: invalid_grant'));
  const field = dialog.getByLabelText<HTMLInputElement>('Sign-in code');
  expect([field.value, field.disabled]).toEqual(['wrong', false]);
});

it('a closed dialog cancels the sign-in', async () => {
  const dialog = await signingIn();
  fireEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(calls('mcp.login.cancel')).toEqual([{ type: 'mcp.login.cancel', ...about }]));
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('a server that needs no code opens its page as before', async () => {
  answers['mcp.login'] = async () => ({ started: true, url: PAGE });
  render(<McpServersPanel provider={'made-up'} profileId="work" />);
  fireEvent.click(await screen.findByTestId('mcp-login-notes'));
  await waitFor(() => expect(window.open).toHaveBeenCalledWith(PAGE, '_blank', 'noopener'));
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('a sign-out reads the servers again', async () => {
  answers['mcp.list'] = async () => list(server(['signOut'], 'signedIn'));
  // A provider that signs out with a command answers with no list.
  answers['mcp.logout'] = async () => {
    answers['mcp.list'] = async () => list(server(['signIn'], 'notSignedIn'));
    return { started: true };
  };
  render(<McpServersPanel provider={'made-up'} profileId="work" item="notes" onItem={() => {}} />);
  fireEvent.click(await screen.findByTestId('mcp-page-logout-notes'));
  await waitFor(() => expect(screen.getByTestId('mcp-auth-notes').textContent).toBe('Not signed in'));
  expect(calls('mcp.logout')).toEqual([{ type: 'mcp.logout', ...about }]);
});

it('a server to use in other accounts that needs a sign-in asks for it', async () => {
  const key = 'user/notes';
  const connector = {
    id: 'notes', service: null, name: 'Notes', label: null, address: null, agentName: 'notes', icon: null, runs: 'remote', server: 'https://notes.example.com/mcp', builtIn: false,
    access: null, signIn: 'oauth', state: 'signedOut', problem: null, accounts: [], newAccounts: true,
  };
  answers['connectors.own'] = async () => ({ servers: { [key]: { on: true, switchable: true, replacedBy: null, importable: true, icon: null } } });
  answers['connectors.import.list'] = async () => ({
    rows: [{ key: 'k', name: 'Notes', icon: null, service: null, runs: 'remote', needsSignIn: true, copies: [{ provider: 'made-up', profileId: 'work', name: 'Work', source: 'user', id: 'notes' }] }],
  });
  answers['connectors.import'] = async () => ({ ...NO_CONNECTORS, connectors: [connector] });
  answers['connectors.sign-in'] = async () => ({ id: 'notes', url: PAGE });
  answers['connectors.sign-in.status'] = async () => ({ state: 'waiting' });
  answers['connectors.sign-in.cancel'] = async () => ({});
  render(<McpServersPanel provider={'made-up'} profileId="work" />);
  fireEvent.click(await screen.findByTestId('mcp-share-notes'));
  await waitFor(() => expect(calls('connectors.sign-in')).toEqual([expect.objectContaining({ id: 'notes' })]));
  expect(await screen.findByRole('dialog')).toHaveTextContent('Notes');
});

it('lists no server that a connector is used in place of', async () => {
  answers['mcp.list'] = async () => list(server([]), { ...server([]), id: 'wiki', name: 'wiki' });
  const its = (replacedBy: string | null) => ({ on: true, switchable: true, replacedBy, importable: false, icon: null });
  answers['connectors.own'] = async () => ({ servers: { 'user/notes': its('c1'), 'user/wiki': its(null) } });
  render(<McpServersPanel provider={'made-up'} profileId="work" />);
  expect(await screen.findByText('wiki')).toBeVisible();
  await waitFor(() => expect(screen.queryByText('notes')).toBeNull());
});

it('names the copy the provider runs, but not one that is off in Atelier', async () => {
  const plugin = (id: string) => ({ ...server([]), id, name: 'notes', source: 'plugin', duplicateOf: 'notes' });
  answers['mcp.list'] = async () => list({ ...server([]), source: 'user' }, plugin('one:notes'), plugin('two:notes'));
  const its = (on: boolean) => ({ on, switchable: true, replacedBy: null, importable: false, icon: null });
  const own = (first: boolean) => async () => ({ servers: { 'user/notes': its(first), 'plugin/one:notes': its(true), 'plugin/two:notes': its(true) } });
  answers['connectors.own'] = own(true);
  render(<McpServersPanel provider={'made-up'} profileId="work" />);
  expect(await screen.findByTestId('mcp-duplicate-one:notes')).toBeVisible();
  expect(screen.getByTestId('mcp-duplicate-two:notes')).toBeVisible();

  answers['connectors.own'] = own(false);
  window.dispatchEvent(new Event('focus'));
  await waitFor(() => expect(screen.queryByTestId('mcp-duplicate-one:notes')).toBeNull());
  expect(screen.getByTestId('mcp-duplicate-two:notes')).toBeVisible();
});
