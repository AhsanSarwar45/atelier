import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { get, type IncomingMessage } from 'node:http';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * The server and the page as the Android app (`android/`) uses them.
 *
 * Two things stand in for the phone: an open `GET /api/push/listen`, which is
 * all its notification service does, and a `window.AtelierApp` object, which is
 * all its window adds to the page.
 *
 * Run: BEADS_E2E_ACP_ADAPTERS=$PWD/tests/fixtures/acp-adapters \
 *        scripts/workbench-e2e.sh tests/e2e/the-android-app.spec.ts
 */

const SHOTS = process.env.SHOTS_DIR ?? 'tests/results/the-android-app';
const FIXTURE = join(__dirname, '..', '.android-app-run');
const REPO = join(FIXTURE, 'repo');
const PHONE = { width: 390, height: 844 };
/** What Chrome on a phone calls itself. */
const ANDROID = 'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36';
const DESKTOP = { width: 1280, height: 800 };
/** What the scripted agent answers at once, and what it answers with a question. */
const ANSWERED = 'say you read this';
const ASKS = 'Say hello.';
const SCRIPTED = process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters');

interface Note { title: string; body: string; href: string; tag: string; at: string; needsAction: boolean }

/** Listens as the app's notification service does. */
async function listen(baseURL: string): Promise<{ notes: Note[]; stop: () => void }> {
  const notes: Note[] = [];
  const answer = await new Promise<IncomingMessage>((resolve, reject) => {
    get(`${baseURL}/api/push/listen?needsAction=true&updates=true`, resolve).on('error', reject);
  });
  expect(answer.headers['content-type']).toContain('text/event-stream');
  let text = '';
  const ready = new Promise<void>((resolve) => {
    answer.on('data', (part: Buffer) => {
      text += part.toString();
      const events = text.split('\n\n');
      text = events.pop() ?? '';
      for (const event of events) {
        const data = event.split('\n').find((line) => line.startsWith('data:'))?.slice(5) ?? '';
        if (event.startsWith('event: ready')) resolve();
        if (event.startsWith('event: note')) notes.push(JSON.parse(data) as Note);
      }
    });
  });
  answer.on('error', () => undefined);
  await ready;
  return { notes, stop: () => answer.destroy() };
}

/** Adds what the app's window adds: an object that takes messages and answers `status`. */
async function insideTheApp(page: Page, status = { version: 1, notifications: 'on', background: true }): Promise<void> {
  await page.addInitScript((answer) => {
    const app = Object.assign(new EventTarget(), {
      said: [] as { type: string }[],
      hear: (message: object) => app.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) })),
      postMessage: (text: string) => {
        const message = JSON.parse(text) as { type: string };
        app.said.push(message);
        if (message.type === 'status') setTimeout(() => app.hear({ type: 'status', ...answer }));
      },
    });
    Object.assign(window, { AtelierApp: app });
  }, status);
}

type AppWindow = Window & { AtelierApp: { said: { type: string }[]; hear: (message: object) => void }; sameLoad?: boolean };
const said = (page: Page) => page.evaluate(() => (window as unknown as AppWindow).AtelierApp.said.map((one) => one.type));

function seedRepository(): void {
  rmSync(FIXTURE, { recursive: true, force: true });
  mkdirSync(join(FIXTURE, 'no-hooks'), { recursive: true });
  mkdirSync(join(REPO, '.atelier'), { recursive: true });
  const git = (...args: string[]) => execFileSync('git', args, { cwd: REPO, encoding: 'utf8' });
  git('init', '-b', 'main');
  git('config', '--local', 'user.name', 'Android App Fixture');
  git('config', '--local', 'user.email', 'android-app@example.invalid');
  git('config', '--local', 'commit.gpgsign', 'false');
  git('config', '--local', 'core.hooksPath', join(FIXTURE, 'no-hooks'));
  writeFileSync(
    join(REPO, '.atelier', 'project.toml'),
    'schema_version = 1\n\n[project]\ndisplay_name = "android-app"\n\n[git]\ncompleted_work_branch = "main"\n',
  );
  git('add', '-A');
  git('commit', '-m', 'start');
}

async function startChat(request: APIRequestContext, project: { id: string; path: string }): Promise<string> {
  const started = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude', permissionMode: 'bypassPermissions' },
  });
  expect(started.ok(), await started.text()).toBe(true);
  return ((await started.json()) as { id: string }).id;
}

async function send(request: APIRequestContext, sessionId: string, text: string): Promise<void> {
  const sent = await request.post('/api/workbench/command', { data: { type: 'prompt.send', sessionId, text } });
  expect(sent.ok(), await sent.text()).toBe(true);
}

async function shoot(page: Page, name: string): Promise<void> {
  await page.waitForTimeout(500);
  await page.screenshot({ path: join(SHOTS, `${name}.png`) });
}

test.describe('the Android app', () => {
  test.describe.configure({ timeout: 90_000 });
  test.beforeAll(() => mkdirSync(SHOTS, { recursive: true }));

  test('hears every finished reply, and opens its chat without loading Atelier again', async ({ page, request, baseURL }) => {
    test.skip(!SCRIPTED, 'needs the scripted ACP agent; run with BEADS_E2E_ACP_ADAPTERS=$PWD/tests/fixtures/acp-adapters');
    seedRepository();
    // Not a test project: those are left out of notifications.
    const made = await request.post('/api/projects', { data: { name: 'android-app', path: REPO } });
    expect(made.status(), await made.text()).toBe(201);
    const project = (await made.json()) as { id: string; path: string };
    const phone = await listen(baseURL!);
    try {
      const chat = await startChat(request, project);
      // The other tests' test notifications arrive here too.
      const heard = () => phone.notes.filter((one) => one.href.includes(chat));
      const updates = () => heard().filter((one) => !one.needsAction);
      await send(request, chat, ANSWERED);
      await expect.poll(() => updates().length, { timeout: 30_000 }).toBe(1);
      await send(request, chat, ANSWERED);
      await expect.poll(() => updates().length, { timeout: 30_000 }).toBe(2);
      expect(heard(), 'a reply was announced as something else').toHaveLength(2);
      const note = heard()[1];
      expect(note).toMatchObject({ body: 'Response ready', needsAction: false, tag: heard()[0].tag });

      // A question needs the user. A message sent instead of an answer cancels
      // that turn, which is not a reply; only the turn after it is.
      await send(request, chat, ASKS);
      await expect.poll(() => heard().length, { timeout: 30_000 }).toBe(3);
      expect(heard()[2]).toMatchObject({ needsAction: true });
      await send(request, chat, ANSWERED);
      await expect.poll(() => updates().length, { timeout: 30_000 }).toBe(3);
      await page.waitForTimeout(2_000);
      expect(updates(), 'the cancelled turn was announced as a reply').toHaveLength(3);

      await insideTheApp(page);
      await page.setViewportSize(PHONE);
      await page.goto('/');
      await expect.poll(() => said(page)).toContain('status');
      await page.evaluate(() => { (window as unknown as AppWindow).sameLoad = true; });
      await page.evaluate((href) => (window as unknown as AppWindow).AtelierApp.hear({ type: 'open', href }), note.href);
      await page.getByTestId('chat-tab').waitFor({ timeout: 30_000 });
      expect(await page.evaluate(() => (window as unknown as AppWindow).sameLoad), 'the page was loaded again').toBe(true);
      // The app compares these two to leave out a notification of the open chat.
      expect(new URL(page.url()).pathname + new URL(page.url()).search).toBe(note.href);
      await shoot(page, 'app-phone');
    } finally {
      phone.stop();
      await request.delete(`/api/projects/${project.id}`);
      rmSync(FIXTURE, { recursive: true, force: true });
    }
  });

  test('switches server from the top right menu, which a browser does not offer', async ({ browser, baseURL }) => {
    for (const [name, viewport] of [['phone', PHONE], ['desktop', DESKTOP]] as const) {
      const context = await browser.newContext({ baseURL, viewport });
      const outside = await context.newPage();
      const inside = await context.newPage();
      await insideTheApp(inside);
      for (const page of [outside, inside]) {
        await page.goto('/');
        if (name === 'phone') await page.getByTestId('shell-menu').click();
        else await page.getByRole('link', { name: 'Settings' }).first().waitFor();
      }
      const option = (page: Page) => name === 'phone' ? page.getByTestId('shell-menu-switch-server') : page.getByRole('button', { name: 'Switch server' });
      await expect(option(outside)).toHaveCount(0);
      await expect(option(inside)).toBeVisible();
      await shoot(outside, `menu-${name}-browser`);
      await shoot(inside, `menu-${name}`);
      await option(inside).click();
      expect(await said(inside)).toContain('switch-server');
      await context.close();
    }
  });

  test('is installed from the top right menu of a phone, and from Settings', async ({ browser, request, baseURL }) => {
    test.skip(!existsSync('public/atelier.apk'), 'needs the app; run scripts/android.sh apk first');
    const file = await request.get('/atelier.apk');
    expect(file.headers()['content-type']).toBe('application/vnd.android.package-archive');
    expect((await file.body()).subarray(0, 2).toString()).toBe('PK');

    const phone = await browser.newContext({ baseURL, viewport: PHONE, userAgent: ANDROID });
    const page = await phone.newPage();
    await page.goto('/');
    await page.getByTestId('shell-menu').click();
    const install = page.getByRole('menuitem', { name: 'Install app' });
    await expect(install).toBeVisible();
    await shoot(page, 'menu-phone-install');
    await install.click();
    await expect(page).toHaveURL(/section=android-app/);
    await expect(page.getByRole('link', { name: 'Open in app' })).toHaveAttribute('href', `atelier://connect?url=${encodeURIComponent(baseURL!)}`);
    await page.mouse.move(0, 0);
    await shoot(page, 'page-phone');
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    const downloading = page.waitForEvent('download');
    await page.getByRole('link', { name: 'Download' }).click();
    expect((await downloading).suggestedFilename()).toBe('atelier.apk');
    await phone.close();

    const desktop = await browser.newContext({ baseURL, viewport: DESKTOP });
    const wide = await desktop.newPage();
    await wide.goto('/settings?section=android-app');
    await expect(wide.getByRole('link', { name: 'Download' })).toBeVisible();
    await shoot(wide, 'page-desktop');
    await desktop.close();

    const inside = await browser.newContext({ baseURL, viewport: PHONE, userAgent: ANDROID });
    const app = await inside.newPage();
    await insideTheApp(app);
    await app.goto('/settings?section=android-app');
    await expect(app.getByText('Version 1', { exact: true })).toBeVisible();
    await expect(app.getByRole('link', { name: 'Download' })).toHaveCount(0);
    await shoot(app, 'page-app');
    await app.getByRole('button', { name: 'Switch server' }).click();
    expect(await said(app)).toContain('switch-server');
    await inside.close();
  });

  test('has its notifications in Settings, which also sends a test notification', async ({ browser, baseURL }) => {
    const phone = await listen(baseURL!);
    try {
      for (const [name, viewport] of [['phone', PHONE], ['desktop', DESKTOP]] as const) {
        const context = await browser.newContext({ baseURL, viewport });
        const page = await context.newPage();
        await page.goto('/settings?section=notifications');
        const before = phone.notes.length;
        await page.getByRole('button', { name: 'Send test notification' }).click();
        await expect(page.getByText('Sent', { exact: true })).toBeVisible();
        await expect.poll(() => phone.notes.length).toBe(before + 1);
        await page.mouse.move(0, 0);
        await shoot(page, `settings-${name}`);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await context.close();
      }

      for (const [name, status, button, message] of [
        ['on', { version: 1, notifications: 'on', background: true }, null, null],
        ['restricted', { version: 1, notifications: 'on', background: false }, 'Allow background use', 'allow-background'],
        ['off', { version: 1, notifications: 'off', background: false }, 'Enable', 'enable-notifications'],
        ['blocked', { version: 1, notifications: 'blocked', background: false }, 'Open Android settings', 'notification-settings'],
      ] as const) {
        const context = await browser.newContext({ baseURL, viewport: PHONE });
        const page = await context.newPage();
        await insideTheApp(page, status);
        await page.goto('/settings?section=notifications');
        await expect(page.getByText('Device notifications')).toBeVisible();
        if (button) await expect(page.getByRole('button', { name: button, exact: true })).toBeVisible();
        await shoot(page, `settings-app-${name}`);
        if (button) {
          await page.getByRole('button', { name: button, exact: true }).click();
          expect(await said(page)).toContain(message);
        }
        await page.getByRole('checkbox', { name: 'Finished responses' }).click();
        expect(await said(page)).toContain('preferences');
        await context.close();
      }
    } finally {
      phone.stop();
    }
  });
});
