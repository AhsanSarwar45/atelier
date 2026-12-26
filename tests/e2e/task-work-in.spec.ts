import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import { foldAll } from '../../src/workbench/fold';
import { proposal } from '../../src/workbench/tasks/__tests__/card-states';

import type { ChatWidget } from '../../src/workbench/chat-widgets';
import type { WbpEvent } from '../../src/workbench/protocol';

/**
 * Create task's Where to work menu, on the proposal card, the waiting bar and
 * the Tasks tab, and the message box's chip for @task, at phone and desktop
 * widths: each is there, opens, and nothing runs off the screen or is cut off
 * without an ellipsis.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/task-work-in.spec.ts
 */

const out = 'tests/results/task-work-in';
/**
 * How long the first thing after a page load may take to appear. Five workers
 * load the app at once, and on a busy machine the project read alone can pass
 * the default five seconds; later assertions keep the default.
 */
const LOADED = { timeout: 30_000 };
const CHAT = 'task-work-in';
let project: { id: string } | null = null;
let folder: string | null = null;

test.beforeAll(() => mkdirSync(out, { recursive: true }));

test.beforeEach(async ({ request }) => {
  const parent = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-mock-wt-')));
  folder = join(parent, 'shop');
  mkdirSync(folder);
  const git = (...args: string[]) => execFileSync('git', args, { cwd: folder! });
  git('init', '-q', '-b', 'main');
  writeFileSync(join(folder, 'README.md'), 'shop\n');
  git('add', '.');
  git('-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'init');
  git('worktree', 'add', '-q', '-b', 'fix/badge', 'worktrees/fix-badge');
  const made = await request.post('/api/projects', { data: { name: 'Shop', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
});

test.afterEach(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  project = null;
  if (folder) rmSync(join(folder, '..'), { recursive: true, force: true });
  folder = null;
});

/** What inside the cards runs past the window or is cut off with no ellipsis. */
async function faults(page: Page, scope: string): Promise<string[]> {
  return page.evaluate((scope) => {
    const out: string[] = [];
    const name = (el: Element) => `${el.tagName.toLowerCase()}${el.getAttribute('data-testid') ? `[${el.getAttribute('data-testid')}]` : ''} "${(el.textContent ?? '').trim().slice(0, 40)}"`;
    const scrollsSideways = (el: Element) => {
      for (let p = el.parentElement; p; p = p.parentElement) {
        const style = getComputedStyle(p);
        if ((style.overflowX === 'auto' || style.overflowX === 'scroll') && p.scrollWidth > p.clientWidth + 1) return true;
      }
      return false;
    };
    for (const root of Array.from(document.querySelectorAll(scope))) {
      const box = root.getBoundingClientRect();
      for (const el of [root, ...Array.from(root.querySelectorAll('*'))]) {
        const style = getComputedStyle(el);
        if (style.display === 'none' || style.visibility === 'hidden') continue;
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        if (!scrollsSideways(el) && (r.right > Math.min(window.innerWidth, box.right) + 1 || r.left < box.left - 1)) out.push(`past the edge: ${name(el)} ${Math.round(r.left)}–${Math.round(r.right)}`);
        if (el.children.length === 0 && el.textContent?.trim() && (style.overflow === 'hidden' || style.overflowX === 'hidden')
          && style.textOverflow !== 'ellipsis' && !style.webkitLineClamp?.match(/\d/) && el.clientWidth > 4 && el.scrollWidth > el.clientWidth + 1) {
          out.push(`cut off: ${name(el)}`);
        }
      }
    }
    return out;
  }, scope);
}

/** Waits for every animation on the page to finish, so a screenshot shows the menu settled. */
async function settled(page: Page) {
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity));
}

async function open(page: Page) {
  const p = { ...proposal, projectId: project!.id, sessionId: CHAT };
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.route(/\/api\/workbench\/tasks\?/, (route) => route.fulfill({ json: { projectId: project!.id, tasks: [] } }));
  await page.route(/\/api\/workbench\/tasks\/[^/]+\/proposals\/\d+$/, (route) => route.fulfill({ json: p }));
  await page.route(/\/api\/workbench\/waiting/, (route) => route.fulfill({ json: [{
    key: 'proposal:7', kind: 'proposal', projectId: project!.id, sessionId: CHAT, task: null, proposal: 7,
    grid: null, row: null, col: null, title: p.title, says: `Proposal: ${p.title}`, short: 'Proposal', since: Date.now(),
    importance: 'blocking', shows: { pinned: true, counted: true, announced: true },
  }] }));
  const trees = [
    { path: folder!, name: 'shop', branch: 'main', isMain: true, dirty: false, bytes: 0, chats: [{ sessionId: CHAT, title: 'Export order', state: 'idle' }] },
    { path: `${folder}/worktrees/fix-badge`, name: 'fix-badge', branch: 'fix/badge', isMain: false, dirty: false, bytes: 0, chats: [] },
    { path: `${folder}/worktrees/${'a-long-worktree-name-'.repeat(4)}end`, name: `${'a-long-worktree-name-'.repeat(4)}end`, branch: 'long', isMain: false, dirty: true, bytes: 0, chats: [] },
  ];
  await page.route(/\/api\/workbench\/command$/, async (route) => {
    const body = route.request().postDataJSON() as { type?: string; sessionId?: string } | null;
    if (body?.type === 'worktrees.list' && body.sessionId === CHAT) return route.fulfill({ json: { trees } });
    return route.continue();
  });
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const widget = { type: 'task', event: 'propose', proposal: p } as unknown as ChatWidget;
  const events: WbpEvent[] = [
    { ...common, seq: 1, type: 'session.started', provider: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' },
    { ...common, seq: 2, type: 'message.started', messageId: 'm', role: 'assistant' },
    { ...common, seq: 3, type: 'text.delta', messageId: 'm', text: `\`\`\`atelier-widget\n${JSON.stringify(widget)}\n\`\`\`` },
    { ...common, seq: 4, type: 'widget', messageId: 'm', widget },
    { ...common, seq: 5, type: 'message.completed', messageId: 'm' },
    { ...common, seq: 6, type: 'session.state', state: 'idle', label: 'Ready' },
  ] as WbpEvent[];
  const view = foldAll(events);
  await page.routeWebSocket(/\/api\/live/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((message) => {
      const text = typeof message === 'string' ? message : gunzipSync(message).toString();
      if ((JSON.parse(text) as { scope?: string }).scope !== CHAT) ws.send(message);
    });
    if (new URL(ws.url()).searchParams.get('chat') === CHAT) {
      setTimeout(() => ws.send(JSON.stringify({ tag: 'chat.snapshot', scope: CHAT, data: JSON.stringify(view) })), 200);
    }
  });
  const row = { sessionId: CHAT, externalId: CHAT, provider: 'claude', title: 'Export order', name: 'Export order', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: folder!, runningElsewhere: false, externalSession: null };
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [row] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { ...row, origin: 'terminal', cwd: folder! } }));
}

for (const size of [{ name: 'desktop', width: 1280, height: 900 }, { name: 'phone', width: 390, height: 844 }]) {
  test(`chat ${size.name}`, async ({ page }) => {
    await page.setViewportSize(size);
    await open(page);
    await page.goto(`/project?id=${project!.id}&tab=chat&chat=${CHAT}`);
    const card = page.getByTestId('task-proposal');
    await expect(card).toBeVisible(LOADED);
    await expect(page.getByTestId('waiting-bar')).toBeVisible();
    await card.scrollIntoViewIfNeeded();
    const arrow = card.getByRole('button', { name: 'Where to work' });
    await expect(arrow, 'SCREEN_WORK_IN no Where to work menu on the card').toBeVisible();
    await expect(page.getByTestId('waiting-bar').getByRole('button', { name: 'Where to work' })).toBeVisible();
    await expect(card.getByTestId('work-in-line')).toContainText('new worktree');
    expect(await faults(page, '[data-testid="task-proposal"]')).toEqual([]);
    expect(await faults(page, '[data-testid="waiting-bar"]')).toEqual([]);
    await page.screenshot({ path: `${out}/chat-${size.name}.png` });
    await arrow.focus();
    await page.keyboard.press('Enter');
    const menu = page.getByRole('menu');
    await expect(menu.getByRole('menuitemradio', { name: /New worktree/ })).toHaveAttribute('aria-checked', 'true');
    expect(await faults(page, '[role="menu"]')).toEqual([]);
    await settled(page);
    await page.screenshot({ path: `${out}/chat-menu-${size.name}.png` });
    await page.keyboard.press('Escape');
    // The menu's closing animation ends before the next one opens.
    await expect(page.getByRole('menu')).toHaveCount(0);
    const composer = page.getByRole('textbox').last();
    await composer.fill('@task make export keep chat order');
    const chip = page.getByRole('button', { name: /^Where to work: / });
    await expect(chip, 'SCREEN_WORK_IN no Where to work chip in the message box').toBeVisible();
    await chip.focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('menu')).toBeVisible();
    await settled(page);
    await page.screenshot({ path: `${out}/composer-menu-${size.name}.png` });
    await page.getByRole('menuitemradio', { name: /fix-badge/ }).click();
    await expect(chip).toContainText('fix-badge');
    expect(await faults(page, '[data-testid="composer-frame"], form')).toEqual([]);
    await page.screenshot({ path: `${out}/composer-${size.name}.png` });
  });
}

test('tasks tab', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open(page);
  await page.goto(`/project?id=${project!.id}&tab=tasks`);
  const row = page.getByTestId('task-waiting-row');
  await expect(row).toBeVisible(LOADED);
  await expect(row.getByRole('button', { name: 'Where to work' }), 'SCREEN_WORK_IN no Where to work menu in the Tasks tab').toBeVisible();
  expect(await faults(page, '[data-testid="task-waiting-row"]')).toEqual([]);
  await page.screenshot({ path: `${out}/tasks-tab.png` });
});

/** A chat whose agent ran atelier chat move fix-badge: before the turn ends, and after the app moved it. */
async function openMoved(page: Page, moved: boolean) {
  const badge = `${folder}/worktrees/fix-badge`;
  const cwd = moved ? badge : folder!;
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const events = [
    { ...common, seq: 1, type: 'session.started', provider: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' },
    { ...common, seq: 2, type: 'message.started', messageId: 'u', role: 'user', composedHere: true },
    { ...common, seq: 3, type: 'text.delta', messageId: 'u', text: 'Fix the badge count in the fix-badge worktree' },
    { ...common, seq: 4, type: 'message.completed', messageId: 'u' },
    { ...common, seq: 5, type: 'message.started', messageId: 'a', role: 'assistant' },
    { ...common, seq: 6, type: 'text.delta', messageId: 'a', text: 'Moving this chat to the fix-badge worktree. I will continue there.' },
    { ...common, seq: 7, type: 'message.completed', messageId: 'a' },
    ...(moved ? [
      { ...common, seq: 8, type: 'message.started', messageId: 'm', role: 'user', from: { kind: 'app', label: 'Moved to fix-badge' } },
      { ...common, seq: 9, type: 'text.delta', messageId: 'm', text: `Moved to fix-badge. This chat now works in ${badge}. Continue the work there.` },
      { ...common, seq: 10, type: 'message.completed', messageId: 'm' },
      { ...common, seq: 11, type: 'session.state', state: 'idle', label: 'Ready' },
    ] : [{ ...common, seq: 8, type: 'session.state', state: 'idle', label: 'Ready' }]),
  ] as WbpEvent[];
  const view = foldAll(events);
  await page.routeWebSocket(/\/api\/live/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((message) => {
      const text = typeof message === 'string' ? message : gunzipSync(message).toString();
      if ((JSON.parse(text) as { scope?: string }).scope !== CHAT) ws.send(message);
    });
    if (new URL(ws.url()).searchParams.get('chat') === CHAT) {
      setTimeout(() => ws.send(JSON.stringify({ tag: 'chat.snapshot', scope: CHAT, data: JSON.stringify(view) })), 200);
    }
  });
  const row = { sessionId: CHAT, externalId: CHAT, provider: 'claude', title: 'Badge count', name: 'Badge count', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: cwd, runningElsewhere: false, externalSession: null };
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [row] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { ...row, origin: 'terminal', cwd } }));
}

for (const moved of [false, true]) {
  test(`agent move ${moved ? 'after' : 'before'}`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await openMoved(page, moved);
    await page.goto(`/project?id=${project!.id}&tab=chat&chat=${CHAT}`);
    await expect(page.getByText('Moving this chat to the fix-badge worktree')).toBeVisible(LOADED);
    if (moved) await expect(page.getByText('Moved to fix-badge').first()).toBeVisible();
    await settled(page);
    await page.screenshot({ path: `${out}/agent-move-${moved ? 'after' : 'before'}.png` });
  });
}
