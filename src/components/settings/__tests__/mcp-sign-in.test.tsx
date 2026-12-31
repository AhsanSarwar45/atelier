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
