/**
 * What the Root access section promises. It is enabled with one button,
 * which asks for the computer's password in the system's password window and
 * nothing else: no command to copy and no passkey prompt, which a desktop
 * browser may hand to a password manager that does not work there. Passkeys
 * are for approving from other devices, and are added there with one button.
 * The words are the ones other apps use for the same things.
 *
 * The server and the browser's passkey prompt are stood in for; whether the
 * root helper really checks the code is answered in server/tests/it/root_grant.rs.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { ROOT_HELPER_VERSION, RootAccessSettings } from '@/components/settings/root-access-settings';
import { createPasskey, onTheComputer } from '@/workbench/root-access/passkey';
import { sendCommand } from '@/workbench/use-session';

vi.mock('@/workbench/use-session', () => ({ sendCommand: vi.fn() }));
vi.mock('@/workbench/root-access/passkey', () => ({ createPasskey: vi.fn(), onTheComputer: vi.fn() }));

const send = vi.mocked(sendCommand);
const made = { credentialId: 'cred', publicKey: 'key' };
type Sent = { type: string; [field: string]: unknown };
const sent = () => send.mock.calls.map(([command]) => command as Sent);

/** A server where root access is on with `count` passkeys, or off when null. */
function server(count: number | null, installed = ROOT_HELPER_VERSION) {
  let passkeys = count;
  let rootHelperVersion = installed;
  send.mockImplementation(async (command) => {
    const c = command as Sent;
    if (c.type === 'sudo.keys') {
      if (passkeys === null) throw new Error('root access is not set up');
      return { count: passkeys, rpIds: ['localhost'], helper: rootHelperVersion } as never; // the root helper's version field
    }
    if (c.type === 'sudo.setup') { passkeys = passkeys ?? 0; rootHelperVersion = ROOT_HELPER_VERSION; return { code: '135790' } as never; }
    if (c.type === 'sudo.disable') { passkeys = null; return {} as never; }
    if (c.type === 'sudo.enroll') { passkeys = (passkeys ?? 0) + 1; return { count: passkeys } as never; }
    throw new Error(`unexpected ${c.type}`);
  });
}

beforeEach(() => {
  send.mockReset();
  vi.mocked(createPasskey).mockReset().mockResolvedValue(made);
  vi.mocked(onTheComputer).mockReset().mockReturnValue(true);
});

describe('root access settings', () => {
  it('is enabled with one button, which asks only for the password', async () => {
    server(null);
    render(<RootAccessSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Enable' }));
    await screen.findByText('On');
    expect(sent().map((c) => c.type)).toContain('sudo.setup');
    expect(sent().map((c) => c.type)).not.toContain('sudo.enroll');
    expect(createPasskey).not.toHaveBeenCalled();
  });

  it('on the computer, offers no passkey prompt: passkeys are added on other devices', async () => {
    server(0);
    render(<RootAccessSettings />);
    await screen.findByText('0 passkeys');
    expect(screen.queryByRole('button', { name: 'Add passkey' })).toBeNull();
    expect(screen.getByText(/Open Atelier on your phone or another device/)).toBeTruthy();
  });

  it('adds a passkey with one button and no code to type from another device', async () => {
    vi.mocked(onTheComputer).mockReturnValue(false);
    server(1);
    render(<RootAccessSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Add passkey' }));
    await screen.findByText('2 passkeys');
    const enroll = sent().find((c) => c.type === 'sudo.enroll');
    expect(enroll).toMatchObject(made);
    expect(enroll).not.toHaveProperty('code');
    expect(screen.queryByRole('textbox')).toBeNull();
  });

  it('is disabled only after confirming', async () => {
    server(1);
    render(<RootAccessSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Disable' }));
    const asked = await screen.findByRole('alertdialog', { name: 'Disable root access?' });
    fireEvent.click(within(asked).getByRole('button', { name: 'Cancel' }));
    expect(sent().map((c) => c.type)).not.toContain('sudo.disable');
    fireEvent.click(screen.getByRole('button', { name: 'Disable' }));
    fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Disable' }));
    expect(await screen.findByRole('button', { name: 'Enable' })).toBeVisible();
    expect(sent().map((c) => c.type)).toContain('sudo.disable');
  });

  it('offers an update when the installed root helper is too old to approve with a password', async () => {
    server(0, 1);
    render(<RootAccessSettings />);
    expect(await screen.findByText('Update required')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Update' }));
    await screen.findByText('On');
    expect(sent().map((c) => c.type)).toContain('sudo.setup');
  });

  it('uses familiar words, with no command, code or time limit', async () => {
    for (const [count, local] of [[null, true], [1, true], [1, false]] as const) {
      vi.mocked(onTheComputer).mockReturnValue(local);
      server(count);
      const { container, unmount } = render(<RootAccessSettings />);
      await screen.findByText(count === null ? 'Off' : '1 passkey');
      expect(container.textContent).not.toMatch(/setup code|terminal|atelier sudo|minutes/i);
      unmount();
    }
  });

  it('shows why the password window was closed or refused', async () => {
    server(null);
    send.mockImplementationOnce(async () => { throw new Error('root access is not set up'); })
      .mockImplementationOnce(async () => { throw new Error('Authentication canceled'); });
    render(<RootAccessSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Enable' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Authentication canceled'));
  });
});
