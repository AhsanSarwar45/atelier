/**
 * "Copy link" is on every item of a chat, not only on messages: thinking, a
 * command, a permission request and a notice each copy a link that pastes as that item,
 * gives the agent what the item shows, and opens the chat at it. On a phone the
 * same menu is behind the item's time.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/every-item-has-a-link.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { expect, test, type APIRequestContext, type BrowserContext, type Locator, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-item-links');
const SHOTS = process.env.ITEM_LINK_SHOTS ?? 'tests/results/every-item-has-a-link';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

// The tests share one project, so they take turns in one worker.
test.describe.configure({ mode: 'default' });

let project: Project | undefined;
const first = `every-item-has-a-link-${process.pid}`;
let second = '';

/** A finished chat with one item of each kind a chat is mostly made of. */
function seedChat() {
  const at = Date.now() - 600_000;
  const plain = { parentId: null, done: true, images: [], comparisons: [], widgets: [] };
  const items: Record<string, unknown>[] = [
    { kind: 'message', id: 'm-1', role: 'user', text: 'Clear the old build.', composedHere: true, ...plain },
    { kind: 'thinking', id: 'th-1', text: 'The build folder is stale.', done: true, parentId: null },
    {
      kind: 'ask', id: 'ask-1', toolName: 'Bash', title: 'rm -rf build', chosen: 'allow', parentId: null, askedBy: null,
      options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }],
    },
    {
      kind: 'tool', id: 'tool-1', name: 'Bash', title: 'rm -rf build', status: 'ok', seconds: 1, summary: null,
      startedAt: at, endedAt: at + 1000, parentId: null, diff: null, input: { command: 'rm -rf build' }, output: 'removed 214 files',
    },
    {
      kind: 'note', id: 'note-1', rank: 'note', noteKind: 'retry', text: 'Retrying request (1 of 2)',
      body: 'Upstream returned 503', family: 'waiting', audience: 'you',
    },
    { kind: 'message', id: 'm-2', role: 'assistant', text: 'The old build is gone.', ...plain },
  ];
  const when = new Date(at).toISOString();
  const db = new DatabaseSync(join(process.env.ATELIER_DATA_DIR!, 'workbench.db'));
  try {
    db.exec('PRAGMA busy_timeout = 5000; BEGIN IMMEDIATE');
    db.prepare(
      `INSERT INTO session (id, provider, project_id, project_path, cwd, permission_mode, title, state, origin,
                            created_at, last_active_at, last_spoke_at)
       VALUES (?, 'claude', ?, ?, ?, 'default', 'Clear the old build', 'dormant', 'app', ?, ?, ?)`,
    ).run(first, project!.id, project!.path, project!.path, when, when, when);
    const add = db.prepare(
      'INSERT INTO transcript_item (session_id, item_key, position, updated_seq, visible, json) VALUES (?, ?, ?, ?, 1, ?)',
    );
    items.forEach((item, i) => add.run(first, `${item.kind}:${item.id}`, i + 1, i + 1, JSON.stringify({ ...item, at: at + i * 1000 })));
    db.prepare(
      'INSERT INTO transcript_projection (session_id, projected_seq, reset_seq, fold_version, event_seq) VALUES (?, ?, 0, 3, ?)',
    ).run(first, items.length, items.length);
    db.exec('COMMIT');
  } finally {
    db.close();
  }
}

async function aChat(request: APIRequestContext): Promise<string> {
  const started = await request.post('/api/workbench/command', {
    data: {
      type: 'session.start',
      projectId: project!.id,
      projectPath: project!.path,
      provider: 'claude',
      permissionMode: 'default',
    },
  });
  expect(started.ok(), await started.text()).toBe(true);
  return ((await started.json()) as { id: string }).id;
}

async function openChat(page: Page, chat: string, item = '') {
  // The provider update notice of the computer this runs on covers Send.
  await page.route('**/api/providers/updates*', (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}${item && `&message=${encodeURIComponent(item)}`}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
}

/** The rows a chat of commands is made of, and the kind each link must name. */
const rows = (page: Page): [string, Locator, RegExp][] => [
  ['thinking', page.getByTestId('thinking-block').first(), /^thinking:th-1$/],
  ['command', page.getByTestId('tool-row').first(), /^tool:tool-1$/],
  ['permission request', page.getByTestId('permission-resolved').first(), /^ask:ask-1$/],
  ['notice', page.getByTestId('note-row').last(), /^note:note-1$/],
];

const clipboard = (page: Page) => page.evaluate(() => navigator.clipboard.readText());

/** Chooses Copy link in the open menu, and gives back the item it names. */
async function copied(page: Page): Promise<string> {
  await page.evaluate(() => navigator.clipboard.writeText(''));
  await page.getByTestId('message-menu-copy-link').click();
  await expect.poll(() => clipboard(page)).toContain('&message=');
  const link = new URL(await clipboard(page));
  expect(link.searchParams.get('chat')).toBe(first);
  return link.searchParams.get('message')!;
}

async function paste(page: Page, context: BrowserContext, text: string) {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.evaluate((words) => navigator.clipboard.writeText(words), text);
  await page.getByTestId('composer-frame').locator('.cm-content').click();
  await page.keyboard.press('ControlOrMeta+V');
}

test.beforeAll(async ({ request }) => {
  mkdirSync(SHOTS, { recursive: true });
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'item link fixture', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
  seedChat();
  second = await aChat(request);
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test('a right-click on any row copies its link', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await openChat(page, first);
  await expect(rows(page)[1]![1]).toBeVisible({ timeout: 60_000 });
  await rows(page)[1]![1].click({ button: 'right', position: { x: 200, y: 12 } });
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${SHOTS}/right-click.png` });
  await page.keyboard.press('Escape');
  for (const [what, row, kind] of rows(page)) {
    await row.click({ button: 'right', position: { x: 30, y: 8 } });
    expect(await copied(page), what).toMatch(kind);
  }
});

test('the link pastes as the item, and the agent is given what it shows', async ({ page, context, request }) => {
  test.setTimeout(120_000);
  const item = 'tool:tool-1';
  await openChat(page, second);
  await paste(page, context, `${new URL(page.url()).origin}/project?id=${project!.id}&tab=chat&chat=${first}&message=${encodeURIComponent(item)}`);
  await expect(page.getByTestId('composer-frame').getByTestId('composer-reference')).toHaveCount(1);
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${SHOTS}/pasted.png` });
  await expect(page.getByTestId('composer')).toHaveValue(`@chat:${first}#${item} `);
  await expect(page.getByTestId('composer-reference')).toContainText('· tool call');

  await page.keyboard.type('say you read this.');
  await page.getByTestId('send-button').click();
  const told = page.getByTestId('assistant-message').filter({ hasText: 'This tool call is what the user points at' });
  await expect(told).toHaveCount(1, { timeout: 60_000 });
  await expect(told).toContainText('rm -rf build');
  await expect(told).toContainText('removed 214 files');
  await page.screenshot({ path: `${SHOTS}/agent-told.png` });

  const read = await request.get(`/api/workbench/chat-text?session=${first}&message=${encodeURIComponent(item)}`);
  expect(await read.text()).toContain(`Tool call ${item} in chat ${first}`);

  // The badge opens the chat with that row marked.
  await page.getByTestId('transcript-rows').getByTestId('mention-chat').first().click();
  await expect.poll(() => new URL(page.url()).searchParams.get('chat')).toBe(first);
  await expect(page.locator(`[data-found][data-transcript-key="${item}"]`)).toBeVisible();
  await page.screenshot({ path: `${SHOTS}/opened.png` });
});

test('on a phone the item\'s time opens the same menu', async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const page = await context.newPage();
  await openChat(page, first);
  await expect(rows(page)[1]![1]).toBeVisible({ timeout: 60_000 });
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${SHOTS}/phone.png` });
  for (const [what, row, kind] of rows(page)) {
    const drawn = page.locator('[data-transcript-key]').filter({ has: row });
    const button = drawn.getByTestId('message-actions');
    await expect(button, what).toHaveCount(1);
    await button.tap();
    if (what === 'command') {
      await page.waitForTimeout(400);
      await page.screenshot({ path: `${SHOTS}/phone-menu.png` });
    }
    expect(await copied(page), what).toMatch(kind);
    await expect(page.getByTestId('message-menu')).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await context.close();
});
