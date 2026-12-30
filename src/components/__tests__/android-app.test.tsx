/**
 * What the web page does when it is shown by Atelier's Android app, and what
 * it offers a phone that does not have the app yet.
 *
 * The app adds one object to the page, `window.AtelierApp`, which takes and
 * sends messages as JSON text. It is the only thing faked here, with the
 * server and the browser's push service. The app's own side of the same
 * messages is tested in `android/app/src/test`.
 */
import { readFileSync } from 'node:fs';

import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { AndroidAppUpdateBanner } from '@/components/android-app-update-banner';
import { AndroidAppSettings } from '@/components/settings/android-app-settings';
import { NotificationSettings } from '@/components/settings/notification-settings';
import { Shell } from '@/components/shell';
import { ANDROID_APP_VERSION, tellPhotoPlace } from '@/workbench/android-app';
import { Terminals } from '@/workbench/terminal-tabs';

type Message = { type: string; [field: string]: unknown };

const APK = 'application/vnd.android.package-archive';

/** A phone's browser, by the name Chrome gives itself there. */
function onAndroid() {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36',
  );
}

/** What the page asked the server for, as "METHOD path". */
let asked: string[];
let apk: string | null;
let testSent: number | null;

beforeEach(() => {
  asked = [];
  apk = APK;
  testSent = 1;
  localStorage.clear();
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {},
  }));
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = new URL(String(input instanceof Request ? input.url : input), location.href).pathname;
    asked.push(`${init?.method ?? 'GET'} ${path}`);
    if (path === '/atelier.apk') return new Response(null, { headers: { 'content-type': apk ?? 'text/html' } });
    if (path === '/api/push/test') {
      return testSent === null
        ? new Response('The notification could not be sent.', { status: 500 })
        : Response.json({ sent: testSent });
    }
    return Response.json([]);
  });
});

afterEach(() => {
  delete (window as unknown as { AtelierApp?: unknown }).AtelierApp;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The page as the Android app shows it. Returns what the page sent the app. */
function insideTheApp(status: Record<string, unknown> = {}): Message[] {
  const sent: Message[] = [];
  const target = new EventTarget();
  const app = Object.assign(target, {
    onmessage: null as ((event: MessageEvent) => void) | null,
    postMessage(text: string) {
      const message = JSON.parse(text) as Message;
      sent.push(message);
      if (message.type !== 'status') return;
      const data = JSON.stringify({ type: 'status', version: 1, notifications: 'on', background: true, ...status });
      queueMicrotask(() => {
        const event = new MessageEvent('message', { data });
        app.onmessage?.(event);
        target.dispatchEvent(event);
      });
    },
  });
  (window as unknown as { AtelierApp: unknown }).AtelierApp = app;
  return sent;
}

/** A message from the app to the page. */
function appSays(message: Message) {
  const app = (window as unknown as { AtelierApp: EventTarget }).AtelierApp;
  act(() => void app.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) })));
}

const drawShell = () =>
  render(<Terminals><Shell bar={<span>corsetta</span>}><div>the work</div></Shell></Terminals>);

/** Opens the phone's top-right menu from the keyboard. */
async function openMenu() {
  fireEvent.keyDown(screen.getByTestId('shell-menu'), { key: 'Enter' });
  return screen.findByTestId('shell-menu-items');
}

const kinds = (sent: Message[]) => sent.map((message) => message.type);

describe('the top-right menu', () => {
  it('has Switch server inside the Android app', async () => {
    const sent = insideTheApp();
    drawShell();
    const item = within(await openMenu()).getByRole('menuitem', { name: 'Switch server' });
    expect(item.querySelector('svg'), 'the item has no icon').not.toBeNull();
    fireEvent.click(item);
    expect(kinds(sent)).toContain('switch-server');
  });

  it('opens Switch server with the keyboard', async () => {
    const sent = insideTheApp();
    drawShell();
    const item = within(await openMenu()).getByRole('menuitem', { name: 'Switch server' });
    item.focus();
    fireEvent.keyDown(item, { key: 'Enter' });
    expect(kinds(sent)).toContain('switch-server');
  });

  it('has Switch server on a wide screen too', async () => {
    const sent = insideTheApp();
    drawShell();
    fireEvent.click(await screen.findByRole('button', { name: 'Switch server' }));
    expect(kinds(sent)).toContain('switch-server');
  });

  it('has no Switch server in a browser', async () => {
    drawShell();
    const menu = await openMenu();
    // The rest of the menu is unchanged.
    expect(within(menu).getByRole('menuitem', { name: 'Settings' })).toBeInTheDocument();
    expect(screen.queryByText('Switch server')).toBeNull();
    // And the app that would show it exists.
    expect(readFileSync('src/components/shell.tsx', 'utf8'), 'Switch server is not built').toContain('Switch server');
  });

  it('has Install app in a browser on Android', async () => {
    onAndroid();
    drawShell();
    await waitFor(() => expect(asked).toContain('HEAD /atelier.apk'));
    const item = await within(await openMenu()).findByRole('menuitem', { name: 'Install app' });
    expect(item).toHaveAttribute('href', '/settings?section=android-app');
    expect(item.querySelector('svg'), 'the item has no icon').not.toBeNull();
  });

  it('has no Install app when this server has no Android app', async () => {
    onAndroid();
    apk = null;
    drawShell();
    await waitFor(() => expect(asked).toContain('HEAD /atelier.apk'));
    expect(within(await openMenu()).queryByText('Install app')).toBeNull();
  });

  it.each([['on a computer', () => undefined], ['inside the Android app', () => { onAndroid(); insideTheApp(); }]])('has no Install app %s', async (_, set) => {
    set();
    drawShell();
    expect(within(await openMenu()).getByRole('menuitem', { name: 'Settings' })).toBeInTheDocument();
    expect(screen.queryByText('Install app')).toBeNull();
    expect(asked).not.toContain('HEAD /atelier.apk');
  });
});

describe('notification settings inside the Android app', () => {
  it('shows what Android allows', async () => {
    insideTheApp({ notifications: 'on', background: true });
    render(<NotificationSettings />);
    expect(await screen.findByText('On, even when Atelier is closed')).toBeInTheDocument();
    expect(screen.queryByText('Not supported by this browser')).toBeNull();
  });

  it('asks Android for permission', async () => {
    const sent = insideTheApp({ notifications: 'off', background: true });
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Enable' }));
    expect(kinds(sent)).toContain('enable-notifications');
  });

  it('opens Android settings when notifications are blocked', async () => {
    const sent = insideTheApp({ notifications: 'blocked', background: true });
    render(<NotificationSettings />);
    expect(await screen.findByText('Blocked in Android settings')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Open Android settings' }));
    expect(kinds(sent)).toContain('notification-settings');
  });

  it('offers to allow the background when Android restricts it', async () => {
    const sent = insideTheApp({ notifications: 'on', background: false });
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Allow background use' }));
    expect(kinds(sent)).toContain('allow-background');
  });

  it('tells the app which notifications are wanted', async () => {
    const sent = insideTheApp();
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('checkbox', { name: 'Finished responses' }));
    fireEvent.click(await screen.findByRole('checkbox', { name: 'High-scoring videos' }));
    expect(sent).toContainEqual({ type: 'preferences', needsAction: true, updates: false, off: ['worker', 'finished', 'video'] });
  });

});

describe('the Android app’s settings page inside the app', () => {
  it('offers a newer app, and only then', async () => {
    insideTheApp({ version: 0 });
    const old = render(<AndroidAppSettings />);
    expect(await screen.findByRole('link', { name: 'Update' })).toHaveAttribute('href', '/atelier.apk');
    old.unmount();

    insideTheApp({ version: 9999 });
    render(<AndroidAppSettings />);
    expect(await screen.findByText('Version 9999')).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Update' })).toBeNull();
    expect(screen.queryByRole('link', { name: 'Download' })).toBeNull();
  });

  it('shows the server and switches it', async () => {
    const sent = insideTheApp();
    render(<AndroidAppSettings />);
    expect(await screen.findByText(location.host)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Switch server' }));
    expect(kinds(sent)).toContain('switch-server');
  });
});

describe('the notice of a newer Android app', () => {
  const old = ANDROID_APP_VERSION - 1;

  it('names both versions and offers the file', async () => {
    insideTheApp({ version: old });
    render(<AndroidAppUpdateBanner />);
    const notice = await screen.findByTestId('android-app-update-banner');
    expect(notice).toHaveTextContent(`Atelier for Android update available: v${ANDROID_APP_VERSION}`);
    expect(notice).toHaveTextContent(`You’re running v${old}`);
    expect(within(notice).getByRole('link', { name: 'Update' })).toHaveAttribute('href', '/atelier.apk');
    expect(within(notice).getByRole('link', { name: 'Details' })).toHaveAttribute('href', '/settings?section=android-app');
  });

  it('shows how far the app has downloaded its update, and offers another try when that failed', async () => {
    insideTheApp({ version: old });
    render(<><AndroidAppUpdateBanner /><AndroidAppSettings /></>);
    const notice = await screen.findByTestId('android-app-update-banner');
    const row = screen.getByTestId('android-app');
    for (const place of [notice, row]) await within(place).findByRole('link', { name: 'Update' });

    appSays({ type: 'update', phase: 'downloading' });
    for (const place of [notice, row]) {
      expect(within(place).queryByRole('link', { name: 'Update' })).toBeNull();
      expect(within(place).getByRole('button', { name: 'Updating…' })).toBeDisabled();
    }
    expect(within(notice).queryByRole('button', { name: 'Skip this version' })).toBeNull();
    appSays({ type: 'update', phase: 'downloading', progress: 0.42 });
    for (const place of [notice, row]) expect(place).toHaveTextContent('Downloading — 42%');

    appSays({ type: 'update', phase: 'failed' });
    for (const place of [notice, row]) {
      expect(place).toHaveTextContent("Couldn't download the update");
      expect(within(place).getByRole('link', { name: 'Try again' })).toHaveAttribute('href', '/atelier.apk');
    }

    // The user may press Cancel in Android's installer.
    appSays({ type: 'update', phase: 'downloaded' });
    for (const place of [notice, row]) expect(within(place).getByRole('link', { name: 'Update' })).toBeInTheDocument();
  });

  it('tells the user of an app that cannot install its own update to open the file', async () => {
    insideTheApp({ version: 5 });
    render(<AndroidAppUpdateBanner />);
    expect(await screen.findByText(/Your browser downloads atelier.apk/)).toBeInTheDocument();
  });

  it.each(['Skip this version', 'Dismiss'])('goes away after %s, and only a skipped version stays away', async (name) => {
    insideTheApp({ version: old });
    const first = render(<AndroidAppUpdateBanner />);
    fireEvent.click(await screen.findByRole('button', { name }));
    expect(screen.queryByTestId('android-app-update-banner')).toBeNull();
    first.unmount();

    asked.length = 0;
    render(<AndroidAppUpdateBanner />);
    if (name === 'Dismiss') {
      expect(await screen.findByTestId('android-app-update-banner')).toBeInTheDocument();
      return;
    }
    await waitFor(() => expect(asked).toContain('HEAD /atelier.apk'));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId('android-app-update-banner')).toBeNull();
  });

  it.each([
    ['the app is current', () => insideTheApp({ version: ANDROID_APP_VERSION })],
    ['this server has no Android app', () => { apk = null; insideTheApp({ version: old }); }],
    ['the page is in a browser', onAndroid],
  ])('is not there when %s', async (_, set) => {
    set();
    render(<AndroidAppUpdateBanner />);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByTestId('android-app-update-banner')).toBeNull();
  });
});

describe('a photo from the Android app’s camera', () => {
  it('is told where its thumbnail was drawn', async () => {
    const sent = insideTheApp();
    const told = tellPhotoPlace('one');
    // The thumbnail is drawn a moment after the photo is attached.
    const thumbnail = document.createElement('div');
    thumbnail.dataset.attachment = 'one';
    thumbnail.getBoundingClientRect = () => new DOMRect(10, 600, 80, 60);
    document.body.append(thumbnail);
    await told;
    thumbnail.remove();
    expect(sent).toEqual([{ type: 'photo', box: { x: 10, y: 600, width: 80, height: 60 } }]);
  });

  it('is told that it has no place when it was not attached', async () => {
    const sent = insideTheApp();
    await tellPhotoPlace(undefined);
    expect(sent).toEqual([{ type: 'photo' }]);
  });
});

describe('the Android app’s settings page in a browser', () => {
  it('offers the Android app and connects it to this address', async () => {
    render(<AndroidAppSettings />);
    const download = await screen.findByRole('link', { name: 'Download' });
    expect(download).toHaveAttribute('href', '/atelier.apk');
    expect(screen.getByText('Atelier for Android')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open in app' }))
      .toHaveAttribute('href', `atelier://connect?url=${encodeURIComponent(location.origin)}`);
  });

  it('offers no download when this server has no Android app', async () => {
    apk = null;
    render(<AndroidAppSettings />);
    expect(await screen.findByText('Not included in this build')).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Download' })).toBeNull();
    expect(screen.queryByRole('link', { name: 'Open in app' })).toBeNull();
  });
});

describe('notification settings in a browser', () => {
  it('leave the Android app to its own page', async () => {
    render(<NotificationSettings />);
    await screen.findByText('Not supported by this browser');
    expect(screen.queryByRole('link', { name: 'Download' })).toBeNull();
    expect(screen.queryByText('Mobile notifications'), 'the advice that does not work is still there').toBeNull();
  });

  it('still says On, even when Atelier is closed, after a reload', async () => {
    localStorage.setItem('atelier.notification-preferences.v1', JSON.stringify({ needsAction: true, updates: true, device: true }));
    vi.stubGlobal('Notification', Object.assign(vi.fn(), { permission: 'granted' }));
    vi.stubGlobal('PushManager', vi.fn());
    const registration = { pushManager: { getSubscription: async () => ({ endpoint: 'https://push.example.com/one' }) } };
    vi.stubGlobal('navigator', Object.assign(Object.create(navigator), {
      serviceWorker: { ready: Promise.resolve(registration), getRegistration: async () => registration },
    }));
    render(<NotificationSettings />);
    expect(await screen.findByText('On, even when Atelier is closed')).toBeInTheDocument();
  });
});

describe('the test notification', () => {
  it('is sent by the server', async () => {
    insideTheApp();
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Send test notification' }));
    expect(await screen.findByText('Sent')).toBeInTheDocument();
    expect(asked).toContain('POST /api/push/test');
  });

  it('says so when no device is connected', async () => {
    testSent = 0;
    insideTheApp();
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Send test notification' }));
    expect(await screen.findByText('No device is connected')).toBeInTheDocument();
  });

  it('says so when sending failed', async () => {
    testSent = null;
    insideTheApp();
    render(<NotificationSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Send test notification' }));
    expect(await screen.findByText("Couldn't send the test notification")).toBeInTheDocument();
  });
});

describe('the version of the Android app', () => {
  it('is the same in the page and in the app', () => {
    const page = readFileSync('src/workbench/android-app.ts', 'utf8').match(/ANDROID_APP_VERSION = (\d+)/)?.[1];
    const app = readFileSync('android/app/build.gradle.kts', 'utf8').match(/versionCode = (\d+)/)?.[1];
    expect(page).toBeDefined();
    expect(page).toBe(app);
  });
});
