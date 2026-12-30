/**
 * Settings > Notifications: one checkbox for each kind of notification, and
 * where each choice goes: this device's storage, the server's push record and
 * the Android app.
 *
 * `server/tests/fixtures/notification-kinds.json` lists the kinds, and the
 * server's tests are held to the same file.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { NotificationSettings } from '@/components/settings/notification-settings';
import { settingIcon } from '@/components/settings/setting-icons';
import { appPages, searchSettings } from '@/components/settings/settings-map';
import { WorkbenchStatus } from '@/workbench/globals';

import contract from '../../../../server/tests/fixtures/notification-kinds.json';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('@/workbench/live', () => ({ useLiveSessions: () => [] }));

const STORED = 'atelier.notification-preferences.v1';
const ALL = [...contract.needsAction, ...contract.updates];
const NEEDS_ACTION = contract.needsAction.map((one) => one.kind);

let rows: object[];
let subscribed: Record<string, unknown>[];

beforeEach(() => {
  rows = [];
  subscribed = [];
  localStorage.clear();
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = new URL(String(input instanceof Request ? input.url : input), location.href).pathname;
    if (path === '/api/workbench/notifications') return Response.json(rows);
    if (path === '/api/push/key') return Response.json({ key: 'AAAA' });
    if (path === '/api/push/subscribe') {
      subscribed.push(JSON.parse(String(init?.body)) as Record<string, unknown>);
      return new Response(null, { status: 204 });
    }
    return Response.json([]);
  });
});

afterEach(() => {
  delete (window as unknown as { AtelierApp?: unknown }).AtelierApp;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The checkbox of a kind, by its accessible name. */
const box = (label: string) => screen.findByRole('checkbox', { name: label });
const checkedLabels = () => screen.getAllByRole('checkbox', { checked: true }).map((one) => document.querySelector(`label[for="${one.id}"]`)?.textContent);

/** The page as the Android app shows it. Returns the preferences the page sent it. */
function insideTheApp() {
  const sent: Record<string, unknown>[] = [];
  const app = Object.assign(new EventTarget(), {
    postMessage: (text: string) => {
      const message = JSON.parse(text) as Record<string, unknown>;
      if (message.type === 'preferences') sent.push(message);
    },
  });
  Object.assign(window, { AtelierApp: app });
  return sent;
}

describe('the notification settings', () => {
  it('have one checkbox for each kind, under its heading', () => {
    render(<NotificationSettings />);
    for (const [heading, kinds] of [['Needs action', contract.needsAction], ['Updates', contract.updates]] as const) {
      const group = screen.getByRole('heading', { name: heading }).closest('section')!;
      const labels = within(group).getAllByRole('checkbox').map((one) => group.querySelector(`label[for="${one.id}"]`)?.textContent);
      expect(labels, `the checkboxes under ${heading}`).toEqual(kinds.map((one) => one.label));
    }
  });

  it('start with every kind enabled except worker requests', async () => {
    render(<NotificationSettings />);
    await box('Questions');
    expect(checkedLabels()).toEqual(ALL.filter((one) => one.default).map((one) => one.label));
  });

  it('change one kind and leave the others', async () => {
    const page = render(<NotificationSettings />);
    fireEvent.click(await box('Task reviews'));
    fireEvent.click(await box('Worker requests'));
    page.unmount();

    render(<NotificationSettings />);
    await waitFor(() => expect(checkedLabels()).toEqual(ALL.map((one) => one.label).filter((label) => label !== 'Task reviews')));
  });

  it('keep what was off before there were kinds', async () => {
    localStorage.setItem(STORED, JSON.stringify({ needsAction: true, updates: false, device: false }));
    render(<NotificationSettings />);
    await box('Questions');
    await waitFor(() => expect(checkedLabels()).toEqual(contract.needsAction.filter((one) => one.default).map((one) => one.label)));
  });

  it('survive a saved value that cannot be read', async () => {
    localStorage.setItem(STORED, JSON.stringify({ off: 'everything', device: true }));
    render(<NotificationSettings />);
    await box('Questions');
    expect(checkedLabels()).toEqual(ALL.filter((one) => one.default).map((one) => one.label));
  });

  it('are found by the settings search, each with an icon', () => {
    for (const { label } of ALL) {
      expect(searchSettings(appPages([]), label), `searching for ${label}`).toContainEqual(expect.objectContaining({ page: 'notifications', find: label }));
      expect(settingIcon(label), `the icon of ${label}`).toBeTruthy();
    }
  });
});

describe('a notification kind that is off', () => {
  it('is sent to the Android app', async () => {
    const sent = insideTheApp();
    render(<NotificationSettings />);
    fireEvent.click(await box('Finished responses'));
    expect((sent.at(-1)?.off as string[]).toSorted()).toEqual(['finished', 'worker']);
    // An app from before there were kinds reads only these two.
    expect(sent.at(-1)).toMatchObject({ needsAction: true, updates: true });
    fireEvent.click(await box('High-scoring videos'));
    expect(sent.at(-1)).toMatchObject({ needsAction: true, updates: false });
  });

  it('is saved with this browser’s push subscription', async () => {
    localStorage.setItem(STORED, JSON.stringify({ needsAction: true, updates: true, device: true }));
    vi.stubGlobal('Notification', Object.assign(vi.fn(), { permission: 'granted' }));
    vi.stubGlobal('PushManager', vi.fn());
    const subscription = {
      endpoint: 'https://push.example.com/one', getKey: () => new Uint8Array([1, 2, 3]).buffer,
      options: { applicationServerKey: new Uint8Array([0, 0, 0]).buffer },
    };
    const registration = { pushManager: { getSubscription: async () => subscription } };
    vi.stubGlobal('navigator', Object.assign(Object.create(navigator), {
      serviceWorker: { ready: Promise.resolve(registration), getRegistration: async () => registration },
    }));
    render(<NotificationSettings />);
    await screen.findByText('On, even when Atelier is closed');
    fireEvent.click(await box('Errors'));
    await waitFor(() => expect(subscribed).toHaveLength(1));
    expect((subscribed[0].off as string[]).toSorted()).toEqual(['error', 'worker']);
  });

  it('is left out of the notifications menu and its count', async () => {
    rows = ALL.map(({ kind, label }) => ({
      id: kind, key: kind, item: null, kind, name: `Chat about ${label}`, projectId: 'p1', projectName: 'Keystone', state: 'idle',
      says: 'Response ready', href: `/project?id=p1&chat=${kind}`, needsAction: NEEDS_ACTION.includes(kind), at: '2026-12-30T08:00:00Z', silent: false,
    }));
    const settings = render(<NotificationSettings />);
    fireEvent.click(await box('Task reviews'));
    settings.unmount();

    await act(async () => void render(<WorkbenchStatus />));
    expect(await screen.findByTestId('tray-count')).toHaveTextContent(String(ALL.length - 2));
    fireEvent.click(screen.getByTestId('tray-badge'));
    expect(await screen.findByText('Chat about Questions')).toBeInTheDocument();
    expect(screen.queryByText('Chat about Task reviews')).toBeNull();
    expect(screen.queryByText('Chat about Worker requests')).toBeNull();
  });
});
