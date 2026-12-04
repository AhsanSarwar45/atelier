import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync, chmodSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import { foldAll } from '../../src/workbench/fold';

import type { ChatWidget } from '../../src/workbench/chat-widgets';
import type { WbpEvent } from '../../src/workbench/protocol';

/**
 * Root access for a chat, end to end, on the computer Atelier runs on. Settings
 * offers no passkey prompt there; an agent asks for a grant; the user
 * approves it in the chat with their password in the system's password window
 * (here a stand-in that lets it through); the root helper then runs what the grant
 * lists and nothing else. No virtual passkey is set up, so a passkey prompt
 * would fail these tests.
 *
 * The root helper is the real program in test mode, run as this user on a scratch
 * root with stub tools. The passkey is Chrome's virtual authenticator.
 *
 * Run: ATELIER_SUDO_SOCKET="$WORKBENCH_E2E_RUN/sudo.sock" scripts/workbench-e2e.sh tests/e2e/root-grant.spec.ts
 */

const results = 'tests/results/root-grant';
const CHAT = 'root-grant';
const CODE = '424242';
const socket = process.env.ATELIER_SUDO_SOCKET!;
const binary = process.env.ATELIER_BINARY ?? join(process.cwd(), 'server/target/debug/atelier');
// Passkeys need a host name, not an address.
const origin = process.env.BEADS_E2E_URL!.replace('127.0.0.1', 'localhost');

test.describe.configure({ mode: 'serial' });

let scratch = '';
let rootHelper: ChildProcess | null = null;
let project: { id: string } | null = null;
let folder: string | null = null;

const callsLog = () => (existsSync(join(scratch, 'calls.log')) ? readFileSync(join(scratch, 'calls.log'), 'utf8') : '');

function sudo(args: string[], input = ''): string {
  return execFileSync(binary, ['sudo', ...args], { input, env: { ...process.env, ATELIER_SUDO_SOCKET: socket } }).toString();
}

test.beforeAll(async () => {
  expect(socket, 'ATELIER_SUDO_SOCKET is set for this run').toBeTruthy();
  mkdirSync(results, { recursive: true });
  scratch = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-root-grant-')));
  for (const dir of ['root/etc/pipewire', 'bin', 'state']) mkdirSync(join(scratch, dir), { recursive: true });
  writeFileSync(join(scratch, 'installed'), '');
  const stub = (name: string, body: string) => {
    writeFileSync(join(scratch, 'bin', name), `#!/bin/sh\n${body}`);
    chmodSync(join(scratch, 'bin', name), 0o755);
  };
  stub('dnf', `echo "dnf $*" >> "${scratch}/calls.log"\n`);
  stub('rpm', `echo "package $2 is not installed"; exit 1\n`);
  stub('systemctl', `echo "systemctl $*" >> "${scratch}/calls.log"\n`);
  writeFileSync(join(scratch, 'state/keys.json'), '[]');
  rootHelper = spawn(binary, ['sudo', 'serve', '--socket', socket, '--state', join(scratch, 'state'), '--root', join(scratch, 'root'),
    '--bin', join(scratch, 'bin'), '--keys', join(scratch, 'state/keys.json'), '--rp-id', 'localhost', '--enroll-code', CODE], { stdio: 'inherit' });
  await expect.poll(() => existsSync(socket), { timeout: 30_000 }).toBe(true);
});

test.afterAll(() => {
  rootHelper?.kill();
  rootHelper = null;
  if (scratch) rmSync(scratch, { recursive: true, force: true });
  if (existsSync(socket)) rmSync(socket);
});

test.beforeEach(async ({ request }) => {
  folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-root-grant-project-')));
  const made = await request.post('/api/projects', { data: { name: 'Root access', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
});

test.afterEach(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  project = null;
  if (folder) rmSync(folder, { recursive: true, force: true });
  folder = null;
});

/** The chat as the agent left it: it ran `atelier sudo request`, which printed the card. */
async function chatWith(page: Page, widget: ChatWidget) {
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const command = 'atelier sudo request';
  const events: WbpEvent[] = [
    { ...common, seq: 1, type: 'session.started', provider: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' },
    { ...common, seq: 2, type: 'tool.started', toolCallId: 'run', name: 'Bash', title: command, input: { command }, parentToolCallId: null },
    { ...common, seq: 3, type: 'tool.completed', toolCallId: 'run', ok: true, output: `\`\`\`atelier-widget\n${JSON.stringify(widget)}\n\`\`\``, presented: [widget] },
    { ...common, seq: 4, type: 'session.state', state: 'idle', label: 'Ready' },
  ];
  const view = foldAll(events);
  await page.routeWebSocket(/\/api\/live/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((message) => {
      const text = typeof message === 'string' ? message : gunzipSync(message).toString();
      const frame = JSON.parse(text) as { scope?: string };
      if (frame.scope !== CHAT) ws.send(message);
    });
    if (new URL(ws.url()).searchParams.get('chat') === CHAT) {
      setTimeout(() => ws.send(JSON.stringify({ tag: 'chat.snapshot', scope: CHAT, data: JSON.stringify(view) })), 200);
    }
  });
  const row = { sessionId: CHAT, externalId: CHAT, provider: 'claude', title: 'Root access', name: 'Root access', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: folder!, runningElsewhere: false, externalSession: null };
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [row] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { ...row, origin: 'terminal', cwd: folder! } }));
  await page.goto(`${origin}/project?id=${project!.id}&tab=chat&chat=${CHAT}`);
}

const card = (page: Page) => page.locator('[data-testid="chat-widget"][data-widget="root-grant"]');

test('on the computer, Settings shows root access on with no passkey prompt', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${origin}/settings?section=root-access`);
  await expect(page.getByText('On', { exact: true })).toBeVisible();
  await expect(page.getByText('0 passkeys')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add passkey' })).toHaveCount(0);
  await expect(page.getByText(/setup code|atelier sudo|10 minutes/i)).toHaveCount(0);
  await page.screenshot({ path: join(results, 'settings-after.png') });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByText('0 passkeys')).toBeInViewport();
  await page.screenshot({ path: join(results, 'settings-phone.png') });
});

test('an agent\'s grant is approved in the chat with the computer password, and only it runs', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const grant = JSON.parse(sudo(['request', '--json'], JSON.stringify({
    title: 'Fix audio after the kernel update', why: 'wireplumber crashes on the new kernel', minutes: 60, scope: 'listed',
    packages: { install: ['pipewire'], reinstall: [], remove: [] }, services: [{ name: 'wireplumber', actions: ['restart'] }],
    files: ['/etc/pipewire/pipewire.conf'],
  }))) as { id: string };
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await expect(page.getByTestId('root-access-bar').getByText('Fix audio after the kernel update')).toBeVisible();

  expect(() => sudo(['package', 'install', grant.id, 'pipewire'])).toThrow();
  await page.getByTestId('root-access-bar').getByRole('button', { name: 'Approve', exact: true }).click();
  await expect(page.getByTestId('root-access-bar').getByText('Approved')).toBeVisible();

  sudo(['package', 'install', grant.id, 'pipewire']);
  expect(() => sudo(['package', 'install', grant.id, 'openssh-server'])).toThrow();
  expect(callsLog()).toContain('pipewire');
  expect(callsLog()).not.toContain('openssh-server');
});

/**
 * A person takes a while to type their password, longer than the ten seconds
 * a request gets. The approval keeps going, the bar says what it is waiting
 * for, and a second press opens no second password window.
 */
test('a slow password still approves, says what it is waiting for, and opens one password window', async ({ page }) => {
  test.setTimeout(90_000);
  const run = process.env.WORKBENCH_E2E_RUN!;
  expect(run, 'WORKBENCH_E2E_RUN is set for this run').toBeTruthy();
  rmSync(join(run, 'elevate.log'), { force: true });
  writeFileSync(join(run, 'password-delay'), '15');
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    const grant = JSON.parse(sudo(['request', '--json'], JSON.stringify({
      title: 'Restart audio', why: 'wireplumber is stuck', minutes: 30, scope: 'listed',
      services: [{ name: 'wireplumber', actions: ['restart'] }],
    }))) as { id: string };
    await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
    const bar = page.getByTestId('root-access-bar');
    await bar.getByRole('button', { name: 'Approve', exact: true }).click();
    await expect(bar.getByText('Waiting for your password in the system window')).toBeVisible({ timeout: 5_000 });
    await expect(bar.getByRole('button', { name: /Approve/ })).toBeDisabled();
    await page.screenshot({ path: join(results, 'waiting-for-password.png') });
    // Past the ten seconds an ordinary request gets.
    await page.waitForTimeout(11_000);
    await expect(bar.getByRole('alert')).toHaveCount(0);
    await expect(bar.getByText('Approved')).toBeVisible({ timeout: 30_000 });
    await expect(bar.getByRole('alert')).toHaveCount(0);
    const opened = readFileSync(join(run, 'elevate.log'), 'utf8').trim().split('\n').filter(Boolean);
    expect(opened, 'the password window was opened once').toHaveLength(1);
  } finally {
    rmSync(join(run, 'password-delay'), { force: true });
  }
});

for (const [name, size] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1440, height: 900 }]] as const) {
  test(`the transcript line fits on a ${name}`, async ({ page }) => {
    await page.setViewportSize(size);
    const grant = JSON.parse(sudo(['request', '--json'], JSON.stringify({
      title: 'Reinstall the graphics driver and rebuild the initramfs after a failed kernel update', why: 'the NVIDIA module did not build for 6.12', minutes: 60, scope: 'listed',
      packages: { install: [], reinstall: ['akmod-nvidia', 'xorg-x11-drv-nvidia', 'xorg-x11-drv-nvidia-cuda-libs'], remove: [] },
      services: [], files: ['/etc/modprobe.d/nvidia-installer-disable-nouveau.conf'],
    }))) as { id: string };
    await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
    const box = page.getByTestId('root-grant-line');
    await expect(box).toContainText('Reinstall the graphics driver');
    const overflow = await box.evaluate((el) => [...el.querySelectorAll('*')].some((child) => child.scrollWidth > child.clientWidth + 1 && getComputedStyle(child).overflowX === 'visible'));
    expect(overflow).toBe(false);
    await page.screenshot({ path: join(results, `line-${name}.png`) });
  });
}

/*
 * The grant pinned above the transcript. A chat's live grant (waiting or
 * approved) sits in a bar under the chat's top bar, beside the Tasks bar, so it
 * stays in view while the agent works and its changed commands pile up. The
 * transcript keeps one line where the agent asked.
 */
const bar = (page: Page) => page.getByTestId('root-access-bar');
const barToggle = (page: Page) => bar(page).getByRole('button', { name: /^Root access/ });

function ask(title: string, scope: 'listed' | 'anything' = 'listed'): { id: string } {
  return JSON.parse(sudo(['request', '--json'], JSON.stringify({
    title, why: 'wireplumber crashes on the new kernel', minutes: 60, scope,
    packages: { install: ['pipewire'], reinstall: [], remove: [] }, services: [], files: [],
  }))) as { id: string };
}

test('a waiting grant is pinned above the transcript, which shows one line for it', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const grant = ask('Pinned: fix audio');
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await expect(bar(page).getByRole('button', { name: 'Approve' })).toBeVisible();
  await expect(card(page)).toHaveCount(0);
  await expect(page.getByTestId('root-grant-line')).toContainText('Pinned: fix audio');
  await page.screenshot({ path: join(results, 'bar-waiting.png') });
});

test('once approved, the bar folds to one line with the time left and stays in view', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const grant = ask('Pinned: fold once answered');
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await bar(page).getByRole('button', { name: 'Approve' }).click();
  await expect(barToggle(page)).toHaveAttribute('aria-expanded', 'false');
  await expect(barToggle(page)).toContainText(/\d+ (h|min)( \d+ min)? left/);
  await expect(bar(page).getByRole('button', { name: 'Revoke' })).toBeHidden();
  await expect(bar(page)).toBeInViewport();
  await page.screenshot({ path: join(results, 'bar-approved.png') });
});

test('the bar opens and shuts from the keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const grant = ask('Pinned: keyboard');
  sudo(['approve', grant.id, '--challenge', (JSON.parse(sudo(['status', grant.id, '--json'])) as { challenge: string }).challenge]);
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await expect(barToggle(page)).toHaveAttribute('aria-expanded', 'false');
  await barToggle(page).focus();
  await page.keyboard.press('Enter');
  await expect(barToggle(page)).toHaveAttribute('aria-expanded', 'true');
  await expect(bar(page).getByRole('button', { name: 'Revoke' })).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(barToggle(page)).toHaveAttribute('aria-expanded', 'false');
});

test('a grant for any command shows its warning with no box inside the bar', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const grant = ask('Pinned: any command', 'anything');
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await expect(bar(page).getByText('Any command as root')).toBeVisible();
  const boxes = await bar(page).evaluate((root) => [...root.querySelectorAll('*')].filter((el) => {
    const s = getComputedStyle(el);
    return ['Top', 'Right', 'Bottom', 'Left'].every((side) => parseFloat(s.getPropertyValue(`border-${side.toLowerCase()}-width`)) > 0);
  }).filter((el) => !el.matches('button, input, [role="checkbox"], [data-slot="badge"]')).length);
  expect(boxes, 'boxes drawn inside the root access bar').toBe(0);
});

for (const [name, size] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1440, height: 900 }]] as const) {
  test(`the bar fits on a ${name}`, async ({ page }) => {
    await page.setViewportSize(size);
    const grant = ask('Reinstall the graphics driver and rebuild the initramfs after a failed kernel update that left the NVIDIA module unbuilt');
    await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
    await expect(bar(page).getByRole('button', { name: 'Approve' })).toBeVisible();
    const overflow = await bar(page).evaluate((el) => [...el.querySelectorAll('*')].some((child) => child.scrollWidth > child.clientWidth + 1 && getComputedStyle(child).overflowX === 'visible'));
    expect(overflow).toBe(false);
    const sticksOut = await bar(page).evaluate((el) => el.getBoundingClientRect().right > window.innerWidth + 1);
    expect(sticksOut).toBe(false);
    await page.screenshot({ path: join(results, `bar-${name}.png`) });
  });
}
