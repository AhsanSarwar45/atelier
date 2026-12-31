/** The MCP servers of a project that are not connectors, and each account's sign-in to them. */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';

import { RepositoryServers, type OnlyServer } from '@/components/settings/connectors/repository-servers';
import type { RepositoryServer, RepositoryServerAccount } from '@/workbench/connectors';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));

const account = (profileId: string, auth: RepositoryServerAccount['auth']): RepositoryServerAccount => ({ profileId, name: profileId, auth, actions: auth === 'signedIn' ? ['signOut'] : ['signIn'] });
const server = (over: Partial<RepositoryServer>): RepositoryServer => ({
  provider: 'made-up', id: 'docs', name: 'docs', source: 'project', file: '.mcp.json', runs: 'remote', transport: 'http', url: 'https://docs.example.com/mcp', command: null, args: [],
  icon: null, on: true, switchable: true, ofAccount: false, replacedBy: null, accounts: [], ...over,
});

let listed: RepositoryServer[];
let refused: string | null;
const calls = (type: string) => sent.mock.calls.map(([command]) => command).filter((command) => command.type === type);

beforeEach(() => {
  vi.spyOn(window, 'open').mockReturnValue(null);
  refused = null;
  sent.mockReset().mockImplementation(async (command: { type: string }) => {
    if (command.type === refused) throw new Error('No');
    if (command.type === 'connectors.repository') return { servers: listed };
    if (command.type === 'mcp.login') return { started: true, url: 'https://sign-in.example/authorize' };
    return {};
  });
});
const draw = (only?: OnlyServer) => render(<RepositoryServers projectId="p1" place="Keystone" folder="/dev/keystone" only={only} />);

it('signs in on the one account that is not signed in', async () => {
  listed = [server({ accounts: [account('work', 'signedIn'), account('home', 'notSignedIn')] })];
  draw();
  expect(await screen.findByTestId('repository-state-docs')).toHaveTextContent(/^Not signed in on .*home/);
  fireEvent.click(screen.getByTestId('repository-login-docs'));
  await waitFor(() => expect(window.open).toHaveBeenCalledWith('https://sign-in.example/authorize', '_blank', 'noopener'));
  expect(calls('mcp.login')).toEqual([expect.objectContaining({ provider: 'made-up', scope: 'project', projectPath: '/dev/keystone', profileId: 'home', id: 'docs' })]);
});

it('asks which account when several are not signed in', async () => {
  listed = [server({ accounts: [account('work', 'notSignedIn'), account('home', 'notSignedIn'), account('spare', 'signedIn')] })];
  draw();
  fireEvent.click(await screen.findByTestId('repository-login-docs'));
  const accounts = within(await screen.findByTestId('repository-accounts'));
  expect(calls('mcp.login')).toEqual([]);
  fireEvent.click(accounts.getByTestId('repository-page-login-work'));
  await waitFor(() => expect(calls('mcp.login')).toEqual([expect.objectContaining({ profileId: 'work' })]));
  await waitFor(() => expect(accounts.getByTestId('repository-page-logout-spare')).toBeEnabled());
  fireEvent.click(accounts.getByTestId('repository-page-logout-spare'));
  await waitFor(() => expect(calls('mcp.logout')).toEqual([expect.objectContaining({ scope: 'project', projectPath: '/dev/keystone', profileId: 'spare', id: 'docs' })]));
});

it('offers no sign-in to a server that is off, and still signs out of it', async () => {
  listed = [server({ on: false, accounts: [account('work', 'signedIn'), account('home', 'notSignedIn')] })];
  draw();
  const row = await screen.findByTestId('repository-server-docs');
  expect(row).not.toHaveTextContent('Not signed in');
  expect(screen.queryByTestId('repository-login-docs')).toBeNull();
  fireEvent.click(within(row).getByRole('button', { name: 'Open docs' }));
  const accounts = within(await screen.findByTestId('repository-accounts'));
  expect(accounts.queryByTestId('repository-page-login-home')).toBeNull();
  expect(accounts.getByTestId('repository-page-logout-work')).toBeEnabled();
});

it('switches a server of the repository for every account', async () => {
  listed = [server({})];
  draw();
  fireEvent.click(await screen.findByTestId('repository-switch-docs'));
  await waitFor(() => expect(calls('connectors.repository.switch')).toEqual([{ type: 'connectors.repository.switch', projectId: 'p1', provider: 'made-up', source: 'project', id: 'docs', on: false }]));
  expect(screen.getByTestId('repository-switch-docs')).not.toBeChecked();
});

it('puts a refused switch back', async () => {
  listed = [server({})];
  refused = 'connectors.repository.switch';
  draw();
  fireEvent.click(await screen.findByTestId('repository-switch-docs'));
  await waitFor(() => expect(calls('connectors.repository.switch')).toHaveLength(1));
  await waitFor(() => expect(screen.getByTestId('repository-switch-docs')).toBeChecked());
});

it('lets an account’s own server into the project, and keeps its row to take it out again', async () => {
  listed = [server({ id: 'notes', name: 'notes', source: 'user', file: 'Account', on: false, switchable: false, ofAccount: true, accounts: [account('work', null)] })];
  draw();
  expect(await screen.findByTestId('project-off-servers')).toHaveTextContent('notes');
  expect(screen.queryByTestId('repository-servers')).toBeNull();
  fireEvent.click(screen.getByTestId('repository-switch-notes'));
  // It is no longer kept out, so the list has it no more.
  listed = [];
  const said = { type: 'mcp.set-enabled', provider: 'made-up', scope: 'project', projectPath: '/dev/keystone', profileId: 'work', source: 'user', id: 'notes' };
  await waitFor(() => expect(calls('mcp.set-enabled')).toEqual([{ ...said, enabled: true }]));
  window.dispatchEvent(new Event('focus'));
  await waitFor(() => expect(calls('connectors.repository')).toHaveLength(2));
  await waitFor(() => expect(screen.getByTestId('repository-switch-notes')).toBeEnabled());
  expect(screen.getByTestId('repository-switch-notes')).toBeChecked();
  fireEvent.click(screen.getByTestId('repository-switch-notes'));
  await waitFor(() => expect(calls('mcp.set-enabled')[1]).toEqual({ ...said, enabled: false }));
});

it('keeps the row of an account’s own server that is taken out again before the list is read', async () => {
  const off = server({ id: 'notes', name: 'notes', source: 'user', file: 'Account', on: false, switchable: false, ofAccount: true, accounts: [account('work', null)] });
  listed = [off];
  draw();
  fireEvent.click(await screen.findByTestId('repository-switch-notes'));
  listed = [];
  await waitFor(() => expect(calls('mcp.set-enabled')).toHaveLength(1));
  window.dispatchEvent(new Event('focus'));
  await waitFor(() => expect(calls('connectors.repository')).toHaveLength(2));
  await waitFor(() => expect(screen.getByTestId('repository-switch-notes')).toBeEnabled());
  fireEvent.click(screen.getByTestId('repository-switch-notes'));
  await waitFor(() => expect(calls('mcp.set-enabled')).toHaveLength(2));
  expect(screen.getByTestId('repository-switch-notes')).not.toBeChecked();
});

it('still says what replaces a server after its switch is refused', async () => {
  listed = [server({ on: false, replacedBy: { id: 'c1', name: 'Docs · Acme' } })];
  refused = 'connectors.repository.switch';
  draw();
  fireEvent.click(await screen.findByTestId('repository-switch-docs'));
  await waitFor(() => expect(calls('connectors.repository.switch')).toHaveLength(1));
  expect(await screen.findByText('Replaced by Docs · Acme')).toBeVisible();
});

it.each([
  ['of the account the address names', 'made-up/notes home', 'home'],
  ['of the repository', 'made-up/docs work', '.mcp.json'],
  ['of the repository, for an account that does not read it', 'made-up/docs gone', '.mcp.json'],
])('opens the page of a server %s', async (_which, item, has) => {
  const own = (profileId: string) => server({ id: 'notes', name: 'notes', source: 'user', file: 'Account', on: false, ofAccount: true, accounts: [account(profileId, 'notSignedIn')] });
  listed = [server({ accounts: [account('work', 'signedIn')] }), own('work'), own('home')];
  render(<RepositoryServers projectId="p1" place="Keystone" folder="/dev/keystone" item={item} onItem={() => {}} />);
  expect(await screen.findByTestId('repository-dialog')).toHaveTextContent(has);
});

it('shows a chat its own server and its own account alone', async () => {
  listed = [server({ accounts: [account('work', 'signedIn'), account('home', 'notSignedIn')] }), server({ id: 'other', name: 'other' })];
  draw({ provider: 'made-up', id: 'docs', profileId: 'work' });
  expect(await screen.findByTestId('repository-server-docs')).toBeVisible();
  expect(screen.queryByTestId('repository-server-other')).toBeNull();
  expect(screen.queryByTestId('repository-login-docs')).toBeNull();
});
