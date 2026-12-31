import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import { foldAll } from '../../src/workbench/fold';

import type { ChatWidget } from '../../src/workbench/chat-widgets';
import type { WbpEvent } from '../../src/workbench/protocol';

/**
 * An agent hands the user one of the app's own controls in the chat, rather
 * than telling them to go find it or to run a command in a terminal. The
 * control is live: it reads the real state from the app, its buttons do what
 * the settings page's do, and it links to that page.
 *
 * The chat is drawn from a recorded transcript; everything the controls read
 * and change is the real server of this run.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/app-controls.spec.ts
 */

const results = 'tests/results/app-controls';
const CHAT = 'app-controls';
const SERVER = 'controlProbe';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const credentials = join(process.env.CLAUDE_SECURESTORAGE_CONFIG_DIR ?? claudeDir, '.credentials.json');

// The tests share the account's MCP servers and new-chat settings, so they take turns.
test.describe.configure({ mode: 'default' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

const controls: ChatWidget[] = [
  { type: 'control', control: 'mcp.server', params: { provider: 'claude', id: SERVER } },
  { type: 'control', control: 'setting', params: { group: 'new-chat' } },
  { type: 'control', control: 'section.appearance' },
];

/**
 * A chat that shows the given widgets, served on the chat's socket: pasted in
 * the assistant's replies, or printed by the command the agent ran.
 */
async function chatWith(page: Page, widgets: ChatWidget[], printedBy?: string) {
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const events: WbpEvent[] = [{ ...common, seq: 1, type: 'session.started', provider: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' }];
  let seq = 2;
  if (printedBy) {
    // What the server keeps of a command's output: the widgets it printed.
    const output = widgets.map((widget) => `\`\`\`atelier-widget\n${JSON.stringify(widget)}\n\`\`\``).join('\n');
    events.push(
      { ...common, seq: seq++, type: 'tool.started', toolCallId: 'run', name: 'Bash', title: printedBy, input: { command: printedBy }, parentToolCallId: null },
      { ...common, seq: seq++, type: 'tool.completed', toolCallId: 'run', ok: true, output, presented: widgets },
      { ...common, seq: seq++, type: 'message.started', messageId: 'after', role: 'assistant' },
      { ...common, seq: seq++, type: 'text.delta', messageId: 'after', text: 'The sign-in is above.' },
      { ...common, seq: seq++, type: 'message.completed', messageId: 'after' },
    );
  }
  (printedBy ? [] : widgets).forEach((widget, index) => {
    const messageId = `control-${index}`;
    events.push(
      { ...common, seq: seq++, type: 'message.started', messageId, role: 'assistant' },
      // The presenter's fence is where the widget is drawn in the message.
      { ...common, seq: seq++, type: 'text.delta', messageId, text: `\`\`\`atelier-widget\n${JSON.stringify(widget)}\n\`\`\`` },
      { ...common, seq: seq++, type: 'widget', messageId, widget },
      { ...common, seq: seq++, type: 'message.completed', messageId },
    );
  });
  events.push({ ...common, seq, type: 'session.state', state: 'idle', label: 'Ready' });
  // The app holds one socket; the chat's history is the recorded one, everything else is the server's.
  const view = foldAll(events);
  await page.routeWebSocket(/\/api\/live/, (ws) => {
    const server = ws.connectToServer();
    // The server has no such chat, so what it says about it is dropped.
    server.onMessage((message) => {
      const text = typeof message === 'string' ? message : gunzipSync(message).toString();
      const frame = JSON.parse(text) as { tag?: string; scope?: string };
      if (frame.scope !== CHAT) ws.send(message);
    });
    const history = () => setTimeout(() => ws.send(JSON.stringify({ tag: 'chat.snapshot', scope: CHAT, data: JSON.stringify(view) })), 200);
    // An open socket is told which chat to follow; a new one has it in its address.
    ws.onMessage((message) => {
      const asked = JSON.parse(String(message)) as { request?: number; chat?: string };
      if (asked.chat !== CHAT) return server.send(message);
      ws.send(JSON.stringify({ tag: 'chat.selected', data: String(asked.request) }));
      history();
    });
    if (new URL(ws.url()).searchParams.get('chat') === CHAT) history();
  });
  const row = { sessionId: CHAT, externalId: CHAT, provider: 'claude', title: 'App controls', name: 'App controls', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: folder!, runningElsewhere: false, externalSession: null };
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [row] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { ...row, origin: 'terminal', cwd: folder! } }));
  // Opened by its address, which a phone and a wide screen both take.
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${CHAT}`);
}

const control = (page: Page, id: string) => page.locator(`[data-testid="chat-widget"][data-widget="control"][data-control="${id}"]`);

let project: { id: string } | null = null;
let folder: string | null = null;

test.beforeEach(async ({ request }) => {
  folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-app-controls-')));
  const made = await request.post('/api/projects', { data: { name: 'App controls', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
  const added = await request.post('/api/workbench/command', {
    data: { type: 'mcp.add', provider: 'claude', scope: 'account', source: 'user', id: SERVER, config: { type: 'http', url: 'https://mcp.example.test/mcp' } },
  });
  expect(added.ok(), await added.text()).toBeTruthy();
});

test.afterEach(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  project = null;
  if (folder) rmSync(folder, { recursive: true, force: true });
  folder = null;
  // The sign-in a test stored goes with the server.
  if (existsSync(credentials)) {
    const stored = JSON.parse(readFileSync(credentials, 'utf8'));
    if (stored.mcpOAuth) delete stored.mcpOAuth[`${SERVER}|e2e`];
    writeFileSync(credentials, JSON.stringify(stored));
  }
  await request.post('/api/workbench/command', { data: { type: 'mcp.remove', provider: 'claude', scope: 'account', source: 'user', id: SERVER } });
});

test('an MCP server that needs sign-in is signed in from the chat, and the control follows', async ({ page, context }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await chatWith(page, controls);
  const mcp = control(page, 'mcp.server');
  await expect(mcp.getByText('Not signed in')).toBeVisible();
  await mcp.screenshot({ path: join(results, 'mcp-not-signed-in.png') });

  const opened = context.waitForEvent('page', { timeout: 15_000 }).catch(() => null);
  const said = page.getByText(/Sign-in opened in the browser|Couldn’t sign in/).first();
  await mcp.getByRole('button', { name: `Sign in to ${SERVER}` }).click();
  // The app's own sign-in ran: either the provider's page opened, or the app said why it could not.
  const popup = await Promise.race([opened, said.waitFor({ timeout: 15_000 }).then(() => null)]);
  await popup?.close();

  // The provider finishes the sign-in by writing its token; the control reads it back.
  const stored = existsSync(credentials) ? JSON.parse(readFileSync(credentials, 'utf8')) : {};
  stored.mcpOAuth = { ...(stored.mcpOAuth ?? {}), [`${SERVER}|e2e`]: { serverName: SERVER, accessToken: 'token', refreshToken: 'refresh', expiresAt: Date.now() + 3_600_000 } };
  writeFileSync(credentials, JSON.stringify(stored));
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect(mcp.getByText('Signed in')).toBeVisible();
  await mcp.screenshot({ path: join(results, 'mcp-signed-in.png') });
});

test('the control an agent\'s command prints is drawn in the chat without being pasted', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await chatWith(page, [controls[0]!], `atelier mcp login ${SERVER} --provider claude`);
  const mcp = control(page, 'mcp.server');
  await expect(mcp.getByText('Not signed in')).toBeVisible();
  await expect(mcp.getByRole('button', { name: `Sign in to ${SERVER}` })).toBeVisible();
  await mcp.screenshot({ path: join(results, 'mcp-from-command.png') });
  await page.screenshot({ path: join(results, 'chat-command-control-after.png') });
});

test('Open in settings goes to the control\'s own page', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await chatWith(page, controls);
  await control(page, 'mcp.server').getByRole('link', { name: 'Open in settings' }).click();
  await expect(page).toHaveURL(new RegExp(`/settings\\?section=claude&tab=connectors&item=${SERVER}`));
  await expect(page.getByTestId(`mcp-server-${SERVER}`)).toBeVisible();
});

test('a setting changed in the chat is the setting the settings page shows', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const before = await (await request.get('/api/settings/new-chat')).json();
  await chatWith(page, controls);
  const group = control(page, 'setting').getByTestId('settings-page');
  await expect(group).toBeVisible();
  const toggle = group.getByRole('switch').first();
  const was = await toggle.getAttribute('aria-checked');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-checked', was === 'true' ? 'false' : 'true');
  await expect.poll(async () => JSON.stringify(await (await request.get('/api/settings/new-chat')).json())).not.toBe(JSON.stringify(before));
  await request.put('/api/settings/new-chat', { data: { set: 'autoApprove', on: before.autoApprove === true } });
  expect((await (await request.get('/api/settings/new-chat')).json()).autoApprove === true).toBe(before.autoApprove === true);
});

test('the controls are worked from the keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await chatWith(page, controls);
  const mcp = control(page, 'mcp.server');
  await expect(mcp.getByText('Not signed in')).toBeVisible();
  await mcp.getByRole('button', { name: `Sign in to ${SERVER}` }).focus();
  await page.keyboard.press('Tab');
  await expect(mcp.getByRole('button', { name: `Remove ${SERVER}` })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(mcp.getByRole('switch')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(mcp.getByRole('link', { name: 'Open in settings' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/settings\?section=claude&tab=connectors/);
});

for (const [name, size] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1440, height: 900 }]] as const) {
  test(`nothing in a control overflows on a ${name}`, async ({ page }) => {
    await page.setViewportSize(size);
    await chatWith(page, controls);
    // A phone shows the button alone, a wide screen the words beside it.
    await expect(control(page, 'mcp.server').getByRole('button', { name: `Sign in to ${SERVER}` })).toBeVisible();
    for (const id of ['mcp.server', 'setting', 'section.appearance']) {
      const frame = control(page, id);
      await expect(frame).toBeVisible();
      const spill = await frame.evaluate((root) => {
        const box = root.getBoundingClientRect();
        return [root, ...root.querySelectorAll('*')].filter((el) => {
          const r = el.getBoundingClientRect();
          // Words wider than their box spill; a switch's invisible touch area does not.
          const words = [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && n.textContent?.trim());
          return r.width > 0 && (r.right > box.right + 1 || r.left < box.left - 1 || words && el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX === 'visible');
        }).map((el) => el.outerHTML.slice(0, 80));
      });
      expect(spill, `${id} spills on a ${name}`).toEqual([]);
      expect(await frame.evaluate((el) => el.getBoundingClientRect().right)).toBeLessThanOrEqual(size.width);
    }
    await page.screenshot({ path: join(results, `controls-${name}.png`), fullPage: true });
  });
}
