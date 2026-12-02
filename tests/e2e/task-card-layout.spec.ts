import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import { foldAll } from '../../src/workbench/fold';
import { ALL_TASKS, inProgress, proposal, review, reviewEvents } from '../../src/workbench/tasks/__tests__/card-states';

import type { ChatWidget } from '../../src/workbench/chat-widgets';
import type { WbpEvent } from '../../src/workbench/protocol';
import type { Task } from '../../src/workbench/tasks/types';

/**
 * The task card at phone, tablet and desktop widths, open in the Tasks tab
 * and folded in a chat: nothing runs off the screen or is cut off without an
 * ellipsis, every control has a name and works from the keyboard, and the
 * history folds a run of checked items into one line.
 *
 * The tasks are the shared card states, served in place of the server's; the
 * project and the chat's socket are this run's real server.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/task-card-layout.spec.ts
 */

const results = 'tests/results/task-card-layout';
const CHAT = 'task-card-layout';
const WIDTHS = [{ name: 'phone', width: 360, height: 760 }, { name: 'tablet', width: 768, height: 1000 }, { name: 'desktop', width: 1440, height: 900 }];

let project: { id: string } | null = null;
let folder: string | null = null;

test.beforeAll(() => mkdirSync(results, { recursive: true }));

test.beforeEach(async ({ request }) => {
  folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-task-card-')));
  const made = await request.post('/api/projects', { data: { name: 'Task card layout', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
});

test.afterEach(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  project = null;
  if (folder) rmSync(folder, { recursive: true, force: true });
  folder = null;
});

const mine = (task: Task): Task => ({ ...task, projectId: project!.id });

/** The project's tasks are the card states. */
async function serveTasks(page: Page) {
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.route(/\/api\/workbench\/tasks\?/, (route) => route.fulfill({ json: { projectId: project!.id, tasks: ALL_TASKS.map(mine) } }));
  await page.route(/\/api\/workbench\/tasks\/[^/]+\/\d+$/, (route) => {
    const number = Number(new URL(route.request().url()).pathname.split('/').pop());
    const task = ALL_TASKS.find((t) => t.number === number)!;
    route.fulfill({ json: { task: mine(task), events: number === review.number ? reviewEvents : [] } });
  });
}

/** A chat whose replies hold the given task cards. */
async function chatWith(page: Page, widgets: ChatWidget[]) {
  const common = { sessionId: CHAT, at: new Date(0).toISOString() };
  const events: WbpEvent[] = [{ ...common, seq: 1, type: 'session.started', provider: 'claude', externalId: CHAT, model: 'opus', cwd: folder!, permissionMode: 'default' }];
  let seq = 2;
  widgets.forEach((widget, index) => {
    const messageId = `task-${index}`;
    events.push(
      { ...common, seq: seq++, type: 'message.started', messageId, role: 'assistant' },
      { ...common, seq: seq++, type: 'text.delta', messageId, text: `\`\`\`atelier-widget\n${JSON.stringify(widget)}\n\`\`\`` },
      { ...common, seq: seq++, type: 'widget', messageId, widget },
      { ...common, seq: seq++, type: 'message.completed', messageId },
    );
  });
  events.push({ ...common, seq, type: 'session.state', state: 'idle', label: 'Ready' });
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
  const row = { sessionId: CHAT, externalId: CHAT, provider: 'claude', title: 'Task cards', name: 'Task cards', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: folder!, runningElsewhere: false, externalSession: null };
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [row] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { ...row, origin: 'terminal', cwd: folder! } }));
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${CHAT}`);
}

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

for (const size of WIDTHS) {
  test(`fits at ${size.name} width: the Tasks tab`, async ({ page }) => {
    await page.setViewportSize(size);
    await serveTasks(page);
    for (const task of ALL_TASKS) {
      await page.goto(`/project?id=${project!.id}&tab=tasks&task=${task.number}`);
      const detail = page.getByTestId('task-detail');
      await expect(detail.getByTestId('task-summary')).toBeVisible();
      expect(await faults(page, '[data-testid="task-detail"]'), `#${task.number} ${task.status}`).toEqual([]);
      await detail.screenshot({ path: `${results}/tab-${task.status}-${size.name}.png` });
    }
  });

  test(`fits at ${size.name} width: the chat`, async ({ page }) => {
    await page.setViewportSize(size);
    await serveTasks(page);
    await chatWith(page, [
      { type: 'task', event: 'propose', proposal: { ...proposal, projectId: project!.id } },
      { type: 'task', event: 'create', task: mine(inProgress) },
      { type: 'task', event: 'create', task: mine(review) },
    ] as ChatWidget[]);
    await expect(page.getByTestId('task-summary')).toHaveCount(3);
    expect(await faults(page, '[data-widget="task"]')).toEqual([]);
    await page.locator('[data-widget="task"]').last().scrollIntoViewIfNeeded();
    await page.screenshot({ path: `${results}/chat-${size.name}.png`, fullPage: true });
  });
}

test('keyboard: every control has a name and the type reasons open from the keyboard', async ({ page }) => {
  await serveTasks(page);
  await page.goto(`/project?id=${project!.id}&tab=tasks&task=${review.number}`);
  const detail = page.getByTestId('task-detail');
  await expect(detail.getByTestId('task-summary')).toBeVisible();
  const unnamed = await detail.locator('button, a[href], [role="button"], input, textarea').evaluateAll((els) =>
    els.filter((el) => !(el.getAttribute('aria-label') || el.textContent?.trim() || el.getAttribute('title') || el.getAttribute('placeholder'))).map((el) => el.outerHTML.slice(0, 80)));
  expect(unnamed).toEqual([]);
  const type = detail.getByRole('button', { name: 'Optimization: why this type' });
  await type.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByText('Nothing is wrong; it is slow.')).toBeVisible();
  await page.keyboard.press('Escape');
  const approve = detail.getByRole('button', { name: 'Approve' });
  await approve.focus();
  await expect(approve).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(detail.getByRole('button', { name: 'Reopen' })).toBeFocused();
});

test('history: a run of checked items is one line that opens', async ({ page }) => {
  await serveTasks(page);
  await page.goto(`/project?id=${project!.id}&tab=tasks&task=${review.number}`);
  const history = page.getByTestId('task-history');
  await expect(history.locator(':scope > li')).toHaveCount(4);
  const checked = history.getByRole('button', { name: 'Checked 6 items' });
  await checked.click();
  await expect(history.getByText('Pages read to open an old chat')).toBeVisible();
});
