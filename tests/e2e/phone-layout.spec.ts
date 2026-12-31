import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type Page } from '@playwright/test';

import { foldAll } from '../../src/workbench/fold';
import { ALL_TASKS, inProgress, review, reviewEvents } from '../../src/workbench/tasks/__tests__/card-states';

import type { ChatWidget } from '../../src/workbench/chat-widgets';
import type { WbpEvent } from '../../src/workbench/protocol';
import type { Task } from '../../src/workbench/tasks/types';

/**
 * How the screens of the app outside Sift arrange their rows on a phone:
 * nothing runs off the screen, and a control that is below the name of its
 * setting begins where the name does. The tasks are the shared card states,
 * served in place of the server's; everything else is this run's real server.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/phone-layout.spec.ts
 */

const SHOTS = 'tests/results/phone-layout';
const CHAT = 'phone-layout';
/** A title whose one word is longer than a phone is wide. */
const LONG: Task = { ...inProgress, number: 900, title: `Fix src/${'components'.repeat(9)}.tsx` };
const TASKS = [...ALL_TASKS, LONG];
const WIDTHS = [360, 412];

let project: { id: string } | null = null;
let folder: string | null = null;

test.beforeAll(() => mkdirSync(SHOTS, { recursive: true }));

test.beforeEach(async ({ request }) => {
  folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-phone-layout-')));
  const made = await request.post('/api/projects', { data: { name: 'Phone layout', path: folder, isTest: true } });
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
  await page.route(/\/api\/workbench\/tasks\?/, (route) => route.fulfill({ json: { projectId: project!.id, tasks: TASKS.map(mine) } }));
  await page.route(/\/api\/workbench\/tasks\/[^/]+\/\d+$/, (route) => {
    const number = Number(new URL(route.request().url()).pathname.split('/').pop());
    const task = TASKS.find((t) => t.number === number)!;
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

test.use({ viewport: { width: 412, height: 915 }, hasTouch: true, isMobile: true });

const SETTINGS = ['general', 'notifications', 'default-agents', 'library&tab=instruction', 'library&tab=files', 'task-types&tab=general', 'task-types&tab=types', 'watchers', 'limits', 'storage&tab=usage', 'storage&tab=cleanup', 'storage&tab=memory', 'access&tab=remote', 'access&tab=root', 'updates', 'claude', 'codex'];

/** What runs off the screen, unless it is inside something that scrolls sideways. */
async function fits(page: Page, where: string): Promise<void> {
  const wide = await page.evaluate(() => {
    const scrolls = (part: Element | null): boolean => part !== null && (/auto|scroll|hidden|clip/.test(getComputedStyle(part).overflowX) || scrolls(part.parentElement));
    return Array.from(document.querySelectorAll('body *'))
      .filter((part) => { const { right, width } = part.getBoundingClientRect(); return width > 0 && right > window.innerWidth + 1 && !scrolls(part.parentElement); })
      .map((part) => part.outerHTML.slice(0, 140));
  });
  expect(wide, `${where}: runs off the screen`).toEqual([]);
}

/** given: the settings of the app. when: each page is opened on a phone. then: a control below a name begins where the name does, and nothing runs off the screen. */
for (const width of WIDTHS) {
  test(`settings at ${width}`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width, height: 915 });
    const off: string[] = [];
    for (const section of SETTINGS) {
      await page.goto(`/settings?section=${section}`);
      await page.waitForLoadState('networkidle', { timeout: 3000 }).catch(() => undefined);
      await fits(page, `${section} at ${width}`);
      off.push(...(await page.locator('[data-setting]').evaluateAll((rows, section) => rows.flatMap((row) => {
        const label = row.querySelector('.text-sm.font-medium');
        const control = Array.from(row.querySelectorAll('button, [role=combobox], input')).find((one) => one.getBoundingClientRect().width > 0 && !one.contains(label));
        if (!label || !control) return [];
        const [name, use] = [label.getBoundingClientRect(), control.getBoundingClientRect()];
        return use.top >= name.bottom && use.left < name.left - 1 ? [`${section}, ${label.textContent}: the name at ${Math.round(name.left)}, the control at ${Math.round(use.left)}`] : [];
      }), section)));
      await page.screenshot({ path: `${SHOTS}/settings-${section.replace(/\W+/g, '-')}-${width}.png` });
    }
    expect(off).toEqual([]);
  });

  /** given: tasks with long titles and results. when: the list, a task and a chat with a task card are opened on a phone. then: nothing runs off the screen, each plan item is beside its icon, and the closed chat list is not seen. */
  test(`tasks and the chat list at ${width}`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width, height: 915 });
    await serveTasks(page);
    await page.goto(`/project?id=${project!.id}&tab=tasks`);
    const title = page.getByTestId('task-row-title').filter({ hasText: 'componentscomponents' });
    await expect(title).toBeVisible();
    const { x, width: wide } = (await title.boundingBox())!;
    expect(x + wide, 'a long word is broken').toBeLessThanOrEqual(width);
    expect(await title.evaluate((part) => part.scrollWidth - part.clientWidth), 'a long word is broken').toBeLessThanOrEqual(1);
    await fits(page, `tasks at ${width}`);
    await page.screenshot({ path: `${SHOTS}/tasks-${width}.png` });

    await chatWith(page, [{ type: 'task', event: 'create', task: mine({ ...inProgress }) }] as ChatWidget[]);
    const items = page.getByTestId('task-plan-item');
    await expect(items.first()).toBeVisible();
    const apart = await items.evaluateAll((all) => all.map((item) => {
      const [icon, text] = [item.querySelector('svg')!.getBoundingClientRect(), item.querySelector('span')!.getBoundingClientRect()];
      return Math.abs(icon.top + icon.height / 2 - (text.top + text.height / 2));
    }));
    expect(Math.max(...apart), 'each text is beside its icon').toBeLessThanOrEqual(4);
    const rail = page.getByTestId('chat-rail');
    if ((await rail.getAttribute('data-open')) === 'true') await page.getByTestId('chat-rail-scrim').click({ position: { x: width - 10, y: 400 } });
    await expect(rail).toHaveAttribute('data-open', 'false');
    await expect.poll(() => rail.evaluate((part) => Math.max(...[part, ...Array.from(part.querySelectorAll('*'))].map((one) => one.getBoundingClientRect().right))), { message: 'nothing of the closed chat list is seen' }).toBeLessThanOrEqual(0);
    await page.screenshot({ path: `${SHOTS}/chat-${width}.png` });
  });
}
