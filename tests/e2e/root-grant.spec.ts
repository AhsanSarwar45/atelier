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
 * Root access for a chat, end to end. The owner trusts a passkey in Settings
 * with the code the helper's setup printed; an agent asks for a grant; the
 * owner approves it in the chat with the passkey; the helper then runs what
 * the grant lists and nothing else.
 *
 * The helper is the real program in test mode, run as this user on a scratch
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
let helper: ChildProcess | null = null;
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
  helper = spawn(binary, ['sudo', 'helper', '--socket', socket, '--state', join(scratch, 'state'), '--root', join(scratch, 'root'),
    '--bin', join(scratch, 'bin'), '--keys', join(scratch, 'state/keys.json'), '--rp-id', 'localhost', '--enroll-code', CODE], { stdio: 'inherit' });
  await expect.poll(() => existsSync(socket), { timeout: 30_000 }).toBe(true);
});

test.afterAll(() => {
  helper?.kill();
  helper = null;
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

async function passkey(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
}

/** The chat as the agent left it: it ran `atelier sudo request`, which printed the card. */
async function chatWith(page: Page, widget: ChatWidget) {
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const command = 'atelier sudo request';
  const events: WbpEvent[] = [
    { ...common, seq: 1, type: 'session.started', brand: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' },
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
  const row = { sessionId: CHAT, externalId: CHAT, brand: 'claude', title: 'Root access', name: 'Root access', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: folder!, runningElsewhere: false, held: null };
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

test('a passkey is trusted in Settings with the setup code', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await passkey(page);
  await page.goto(`${origin}/settings?section=root-access`);
  await page.screenshot({ path: join(results, 'settings-before.png') });
  await page.getByRole('button', { name: 'Add passkey' }).click();
  await page.getByRole('textbox', { name: 'Setup code' }).fill(CODE);
  await page.getByRole('button', { name: 'Add' }).click();
  await expect(page.getByText('1 passkey')).toBeVisible();
  await page.screenshot({ path: join(results, 'settings-after.png') });
  const keys = JSON.parse(readFileSync(join(scratch, 'state/keys.json'), 'utf8')) as unknown[];
  expect(keys).toHaveLength(1);
});

test('an agent\'s grant is approved in the chat with the passkey, and only it runs', async ({ page }) => {
  // The passkey from the test before lives in that page's authenticator, so trust one here with a fresh code.
  await page.setViewportSize({ width: 1280, height: 900 });
  await passkey(page);
  const code = sudo(['enroll-code', '--json']);
  await page.goto(`${origin}/settings?section=root-access`);
  await page.getByRole('button', { name: 'Add passkey' }).click();
  await page.getByRole('textbox', { name: 'Setup code' }).fill(JSON.parse(code).code);
  await page.getByRole('button', { name: 'Add' }).click();
  await expect(page.getByText(/\d+ passkeys?/)).toBeVisible();

  const grant = JSON.parse(sudo(['request', '--json'], JSON.stringify({
    title: 'Fix audio after the kernel update', why: 'wireplumber crashes on the new kernel', minutes: 60, scope: 'listed',
    packages: { install: ['pipewire'], reinstall: [], remove: [] }, services: [{ name: 'wireplumber', actions: ['restart'] }],
    files: ['/etc/pipewire/pipewire.conf'],
  }))) as { id: string };
  await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
  await expect(card(page).getByText('Fix audio after the kernel update')).toBeVisible();
  await card(page).screenshot({ path: join(results, 'card-waiting.png') });

  expect(() => sudo(['package', 'install', grant.id, 'pipewire'])).toThrow();
  await card(page).getByRole('button', { name: 'Approve' }).click();
  await expect(card(page).getByRole('button', { name: 'Revoke' })).toBeVisible();
  await card(page).screenshot({ path: join(results, 'card-approved.png') });

  sudo(['package', 'install', grant.id, 'pipewire']);
  expect(() => sudo(['package', 'install', grant.id, 'openssh-server'])).toThrow();
  expect(callsLog()).toContain('pipewire');
  expect(callsLog()).not.toContain('openssh-server');
});

for (const [name, size] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1440, height: 900 }]] as const) {
  test(`the card fits on a ${name}`, async ({ page }) => {
    await page.setViewportSize(size);
    const grant = JSON.parse(sudo(['request', '--json'], JSON.stringify({
      title: 'Reinstall the graphics driver and rebuild the initramfs after a failed kernel update', why: 'the NVIDIA module did not build for 6.12', minutes: 60, scope: 'listed',
      packages: { install: [], reinstall: ['akmod-nvidia', 'xorg-x11-drv-nvidia', 'xorg-x11-drv-nvidia-cuda-libs'], remove: [] },
      services: [], files: ['/etc/modprobe.d/nvidia-installer-disable-nouveau.conf'],
    }))) as { id: string };
    await chatWith(page, { type: 'root-grant', id: grant.id } as unknown as ChatWidget);
    const box = card(page);
    await expect(box.getByRole('button', { name: 'Approve' })).toBeVisible();
    const overflow = await box.evaluate((el) => [...el.querySelectorAll('*')].some((child) => child.scrollWidth > child.clientWidth + 1 && getComputedStyle(child).overflowX === 'visible'));
    expect(overflow).toBe(false);
    await page.screenshot({ path: join(results, `card-${name}.png`) });
  });
}
