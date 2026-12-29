import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import type { ChatWidget } from '@/workbench/chat-widgets';
import { onTheComputer } from '@/workbench/root-access/passkey';
import { useWaiting, type Waiting } from '@/workbench/waiting';
import { WaitingBar } from '@/workbench/waiting-bar';

// Whether the page is open on the computer Atelier runs on: there the user
// approves with their password, elsewhere with a passkey.
vi.mock('@/workbench/root-access/passkey', async (original) => ({
  ...(await original<typeof import('@/workbench/root-access/passkey')>()),
  onTheComputer: vi.fn(),
}));

/**
 * Root access asked for by an agent is pinned above the chat's composer,
 * and the transcript keeps one line for it. It lists
 * exactly what the agent may do as root, and the user approves it once, with
 * a passkey from another device or with their password on the computer
 * Atelier runs on, narrows it, or denies it. The app's API and the browser's
 * passkey prompt are the only boundaries stubbed.
 */

type Grant = Record<string, unknown>;
let grant: Grant;
let narrowed: string;
let sent: Record<string, unknown>[];
let challenges: string[];

const decode = (value: string) => atob(value.replace(/-/g, '+').replace(/_/g, '/'));
const bytes = (text: string) => new TextEncoder().encode(text).buffer;

const waiting = (): Grant => ({
  id: 'g1', title: 'Fix audio after the kernel update', why: 'wireplumber crashes on the new kernel',
  minutes: 60, scope: 'listed', rollback: 'undo', state: 'waiting', challenge: 'Y2hhbGxlbmdlLTE',
  packages: { install: ['pipewire'], reinstall: ['wireplumber'], remove: [] },
  services: [{ name: 'wireplumber', actions: ['restart'] }],
  files: ['/etc/pipewire/pipewire.conf', '/etc/modprobe.d/alsa-base.conf'],
  added: null, endsAt: null, changes: [],
});

beforeEach(() => {
  vi.mocked(onTheComputer).mockReturnValue(false);
  grant = waiting();
  narrowed = 'bmFycm93ZWQ';
  sent = [];
  challenges = [];
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    const body = init?.body ? JSON.parse(String(init.body)) : {};
    sent.push(body);
    const value = body.type === 'sudo.status' ? grant : body.type === 'sudo.narrow' ? { challenge: narrowed } : {};
    return new Response(JSON.stringify(value), { status: 200, headers: { 'content-type': 'application/json' } });
  }));
  Object.defineProperty(navigator, 'credentials', {
    configurable: true,
    value: {
      get: vi.fn(async (options: CredentialRequestOptions) => {
        challenges.push(new TextDecoder().decode(options.publicKey!.challenge as ArrayBuffer));
        return {
          id: 'Y3JlZA', rawId: bytes('cred'), type: 'public-key',
          response: { authenticatorData: bytes('auth'), clientDataJSON: bytes('client'), signature: bytes('sig'), userHandle: null },
        };
      }),
    },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const widget = { type: 'root-grant', id: 'g1' } as unknown as ChatWidget;
const PIN: Waiting = {
  key: 'root-access:g1:waiting', kind: 'root-access', importance: 'blocking', shows: { pinned: true, counted: true, announced: true },
  projectId: 'p1', sessionId: 's1', task: null, proposal: null, grid: null, row: null, col: null, grant: 'g1',
  title: 'Fix audio after the kernel update', says: 'Root access: Fix audio after the kernel update', short: 'Root access', since: 1,
};
/** The chat's pins with this one grant in them. */
function Pins() {
  useWaiting();
  return <WaitingBar items={[PIN]} tasks={new Map()} />;
}
const pinned = () => render(<Pins />);
/** The pin, opened to the whole grant: it starts folded to one line. */
async function opened() {
  pinned();
  fireEvent.click(await screen.findByRole('button', { name: /^Root access/ }));
}

describe('the pinned root access', () => {
  it('starts a waiting grant folded, opens it on a click, and folds it to one line once approved', async () => {
    pinned();
    const line = await screen.findByRole('button', { name: /^Root access/ });
    expect(line).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
    fireEvent.click(line);
    expect(await screen.findByRole('button', { name: 'Approve' })).toBeVisible();
    grant = { ...waiting(), state: 'approved', endsAt: new Date(Date.now() + 45 * 60_000).toISOString() };
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /^Root access/ })).toHaveAttribute('aria-expanded', 'false'));
    expect(screen.getByRole('button', { name: /^Root access/ })).toHaveTextContent(/45 min left|44 min left/);
    expect(screen.queryByRole('button', { name: 'Revoke' })).toBeNull();
  });

  it('asks what is pinned again once the grant has ended, so its pin goes', async () => {
    grant = { ...waiting(), state: 'ended' };
    const reads = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes('/api/workbench/waiting')).length;
    pinned();
    // Once on opening, and again because the grant is over.
    await waitFor(() => expect(reads()).toBeGreaterThan(1));
  });
});

describe('the root access line in the transcript', () => {
  it('is one line with the title and state, not the whole grant', async () => {
    render(<ChatWidgetView widget={widget} />);
    expect(await screen.findByTestId('root-grant-line')).toHaveTextContent('Fix audio after the kernel update');
    expect(screen.getByTestId('root-grant-line')).toHaveTextContent('Needs input');
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
  });
});

describe('root access card', () => {
  it('lists what the agent asked for and why', async () => {
    await opened();
    const card = await screen.findByTestId('waiting-bar');
    expect(await screen.findByText('Root access: Fix audio after the kernel update')).toBeVisible();
    expect(screen.getByText('wireplumber crashes on the new kernel')).toBeVisible();
    for (const item of ['pipewire', '/etc/pipewire/pipewire.conf', '/etc/modprobe.d/alsa-base.conf']) {
      expect(within(card).getAllByText(item, { exact: false }).length).toBeGreaterThan(0);
    }
    for (const name of ['Approve', 'Edit', 'Deny']) {
      expect(screen.getByRole('button', { name })).toBeEnabled();
    }
  });

  it('approves with a passkey over the grant\'s own challenge', async () => {
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.approve', id: 'g1' })));
    expect(challenges).toEqual([decode('Y2hhbGxlbmdlLTE')]);
    const approval = sent.find((body) => body.type === 'sudo.approve') as { assertion: Record<string, string> };
    expect(Object.keys(approval.assertion).sort()).toEqual(['authenticatorData', 'clientDataJSON', 'credentialId', 'signature']);
  });

  it('on the computer, approves with the password window for the grant as shown, with no passkey prompt', async () => {
    vi.mocked(onTheComputer).mockReturnValue(true);
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual({ type: 'sudo.approve', id: 'g1', challenge: 'Y2hhbGxlbmdlLTE' }));
    expect(challenges).toEqual([]);
  });

  it('on the computer, approves less after an item is unticked, naming the narrowed grant', async () => {
    vi.mocked(onTheComputer).mockReturnValue(true);
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '/etc/modprobe.d/alsa-base.conf' }));
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual({ type: 'sudo.approve', id: 'g1', challenge: narrowed }));
    expect(challenges).toEqual([]);
  });

  it('approves less after an item is unticked', async () => {
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '/etc/modprobe.d/alsa-base.conf' }));
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.approve', id: 'g1' })));
    const narrow = sent.find((body) => body.type === 'sudo.narrow') as { files: string[] } | undefined;
    expect(narrow, 'the card asked for a narrower grant').toBeDefined();
    expect(narrow!.files).toEqual(['/etc/pipewire/pipewire.conf']);
    expect(challenges).toEqual([decode(narrowed)]);
  });

  it('denies without asking for a passkey', async () => {
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: 'Deny' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.deny', id: 'g1' })));
    expect(challenges).toEqual([]);
  });

  it('says plainly when full access has no rollback', async () => {
    grant = { ...waiting(), scope: 'anything', rollback: 'none', packages: null, services: [], files: [] };
    await opened();
    expect(await screen.findByText('No rollback')).toBeVisible();
  });

  it('asks only for the items added to an approved grant', async () => {
    grant = { ...waiting(), state: 'approved', endsAt: new Date(Date.now() + 45 * 60_000).toISOString(),
      added: { packages: { install: ['alsa-ucm'] }, challenge: 'bW9yZQ' } };
    await opened();
    expect(await screen.findByText('Wants 1 more', { exact: false })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.approve', id: 'g1' })));
    expect(challenges).toEqual([decode('bW9yZQ')]);
  });

  it('can be revoked while it is running', async () => {
    grant = { ...waiting(), state: 'approved', endsAt: new Date(Date.now() + 45 * 60_000).toISOString() };
    await opened();
    fireEvent.click(await screen.findByRole('button', { name: /^Root access/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Revoke' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.revoke', id: 'g1' })));
  });

  it('shows what changed when it ends, and undoes all of it', async () => {
    grant = { ...waiting(), state: 'ended', changes: [
      { kind: 'package', action: 'install', target: 'pipewire' },
      { kind: 'file', action: 'write', target: '/etc/pipewire/pipewire.conf' },
    ] };
    // An ended grant has left the bar; its line in the transcript opens to it.
    render(<ChatWidgetView widget={widget} />);
    fireEvent.click(await screen.findByRole('button', { name: /^Root access.*Ended/ }));
    const card = await screen.findByTestId('chat-widget');
    expect(await within(card).findByText('/etc/pipewire/pipewire.conf', { exact: false })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Undo all' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.undo', id: 'g1' })));
  });
});

/**
 * An approval takes time the card does not control: the user typing their
 * password into the system's password window. The root helper and the app keep that progress on the grant,
 * so every place the grant is drawn (the bar, the transcript line, another
 * tab, after a reload) shows the same thing, and Approve cannot be pressed
 * a second time while one is under way.
 */
describe('an approval in progress', () => {
  it('says it is waiting for the password, and Approve cannot be pressed again', async () => {
    grant = { ...waiting(), approval: { step: 'password' } };
    await opened();
    expect(await screen.findByText('Waiting for your password in the system window')).toBeVisible();
    expect(screen.getByRole('button', { name: /Approve/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Deny' })).toBeDisabled();
  });

  it('shows the same progress on the transcript line when it is opened', async () => {
    grant = { ...waiting(), approval: { step: 'password' } };
    render(<ChatWidgetView widget={widget} />);
    fireEvent.click(await screen.findByRole('button', { name: /^Root access/ }));
    expect(await screen.findByText('Waiting for your password in the system window')).toBeVisible();
    expect(screen.getByRole('button', { name: /Approve/ })).toBeDisabled();
  });

  it('shows why the last approval did not go through, and Approve works again', async () => {
    grant = { ...waiting(), problem: 'Authentication canceled' };
    await opened();
    expect(await screen.findByRole('alert')).toHaveTextContent('Authentication canceled');
    expect(screen.getByRole('button', { name: 'Approve' })).toBeEnabled();
  });
});

describe('a grant that names commands', () => {
  it('lists each command as something it will run, and lets the user untick one', async () => {
    grant = { ...waiting(), packages: null, services: [], files: ['/etc/default/grub'],
      commands: [['grub2-mkconfig', '-o', '/boot/grub2/grub.cfg']] };
    vi.mocked(onTheComputer).mockReturnValue(true);
    await opened();
    const bar = await screen.findByTestId('waiting-bar');
    expect(await within(bar).findByText('grub2-mkconfig -o /boot/grub2/grub.cfg')).toBeVisible();
    expect(within(bar).getByText('Run')).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'grub2-mkconfig -o /boot/grub2/grub.cfg' }));
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'sudo.narrow', id: 'g1', commands: [], files: ['/etc/default/grub'] })));
  });
});
