import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { chromium, expect, test as base, type APIRequestContext, type Page } from '@playwright/test';

import { discardFixture } from './fixture-project';
import { writeLongChat } from './fixture-record';

// Run through scripts/workbench-e2e.sh with the worktree's private Chrome.
const test = base.extend<{ project: string }>({
  browser: [async ({}, use) => {
    if (!process.env.CDP_URL) throw new Error('Set CDP_URL with atelier tool chrome env');
    await use(await chromium.connectOverCDP(process.env.CDP_URL));
  }, { scope: 'worker' }],
  project: async ({ request, page }, use) => {
    const run = process.env.WORKBENCH_E2E_RUN;
    if (!run || !process.env.CLAUDE_CONFIG_DIR) throw new Error('Use the isolated workbench runner');
    const path = join(run, randomUUID());
    mkdirSync(path);
    const git = (...args: string[]) => execFileSync('git', [
      '-c', 'core.hooksPath=/dev/null', '-c', 'commit.gpgsign=false', ...args,
    ], { cwd: path });
    let id: string | undefined;
    const records: ReturnType<typeof writeLongChat>[] = [];
    try {
      git('init', '-q', '-b', 'main');
      writeFileSync(join(path, 'README.md'), '# Workshop\n');
      git('add', '.');
      git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'Start project');
      writeFileSync(join(path, 'check.sh'), 'test -f index.txt || { echo MISSING_INDEX; exit 1; }\n');
      const response = await request.post('/api/projects', { data: { name: 'Workshop', path, isTest: true } });
      expect(response.status()).toBe(201);
      id = (await response.json()).id;
      for (const [label, count] of [['Review index', 104], ['Plan launch', 380]] as const) {
        records.push(writeLongChat({
          cwd: path, sessionId: randomUUID(), count,
          said: n => label + ' ' + n + (n % 2 ? '\n\n' + 'Check the draft for updates. '.repeat(2 + n % 13) : ''),
        }));
      }
      await page.route(/\/api\/projects(\?[^/]*)?$/, route => {
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        return route.continue({ url: url.href });
      });
      await use('/project?id=' + id + '&tab=chat');
    } finally {
      try {
        if (id) expect((await request.delete('/api/projects/' + id)).ok()).toBe(true);
      } finally {
        for (const record of records) record.remove();
        discardFixture(path);
      }
    }
  },
});

async function propose(request: APIRequestContext, session: string) {
  const { types } = await (await request.get('/api/workbench/task-types?session=' + session)).json();
  const feature = types.find((type: { name: string }) => type.name === 'feature');
  const payload = {
    type: 'feature', title: 'Update the index', why: 'List new entries',
    plan: {
      outcome: 'The index lists new entries',
      criteria: [{ id: 'index', text: 'The index exists', checks: [{
        name: 'index', kind: 'test', command: 'sh check.sh', given: 'a project',
        when: 'opened', then: 'an index exists', red: 'MISSING_INDEX', files: ['check.sh'],
      }] }],
      requirements: feature.items.map(({ id, text }: { id: string; text: string }) => ({
        id, text, declined: 'Outside the test project',
      })),
    },
  };
  const res = await request.post('/api/workbench/task', { data: { action: 'propose', actor: 'agent', session, payload } });
  expect(res.ok(), await res.text()).toBe(true);
}

async function choose(page: Page, label: string) {
  const row = page.getByTestId('row-name').filter({ hasText: label });
  if (page.viewportSize()!.width < 768 && await page.getByTestId('chat-rail').getAttribute('data-open') !== 'true') {
    await page.getByTestId('chat-rail-toggle').click();
  }
  await row.click();
}

type Sample = {
  id: string | undefined; loading: boolean; text: string; y: number | null;
  last: number | null; folder: number | null; effort: number | null; connectors: number | null;
  top: number; bottom: number; composer: number; overflow: number;
};

async function observe(page: Page, action: () => Promise<void>) {
  await page.evaluate(() => {
    const find = (id: string) => document.querySelector<HTMLElement>('[data-testid="' + id + '"]')!;
    const pane = find('transcript').getBoundingClientRect();
    const middle = pane.y + pane.height / 2;
    const anchor = Array.from(document.querySelectorAll<HTMLElement>('[data-transcript-key]')).find(el => {
      const box = el.getBoundingClientRect();
      return box.top <= middle && box.bottom > middle;
    })?.dataset.transcriptKey;
    if (!anchor) throw new Error('No message in the middle of the conversation');
    const frames: Sample[] = [];
    let raf = 0;
    const sample = () => {
      const rect = find('transcript').getBoundingClientRect();
      const rows = Array.from(document.querySelectorAll<HTMLElement>('[data-transcript-key]'));
      const row = rows.find(el => el.dataset.transcriptKey === anchor);
      frames.push({
        id: find('chat-tab').dataset.sessionId, loading: !!find('chat-loading'),
        text: rows.at(-1)?.textContent?.slice(0, 80) ?? '', y: row?.getBoundingClientRect().top ?? null,
        last: rows.at(-1)?.getBoundingClientRect().bottom ?? null,
        folder: find('chat-folder-chip')?.getBoundingClientRect().left ?? null,
        effort: find('effort-picker')?.getBoundingClientRect().left ?? null,
        connectors: find('chat-connectors')?.getBoundingClientRect().top ?? null,
        top: rect.top, bottom: rect.bottom, composer: find('composer-frame').getBoundingClientRect().top,
        overflow: document.documentElement.scrollWidth - innerWidth,
      });
      raf = requestAnimationFrame(sample);
    };
    sample();
    Object.assign(window, { endChatTrace: () => { cancelAnimationFrame(raf); return frames; } });
  });
  await action();
  // Include deferred renders, the worktree notice and the next status refresh.
  await page.waitForTimeout(1100);
  const frames = await page.evaluate(() => (window as typeof window & { endChatTrace(): Sample[] }).endChatTrace());
  await test.info().attach('frames', { body: JSON.stringify(frames), contentType: 'application/json' });
  await test.info().attach('screen', { body: await page.screenshot(), contentType: 'image/png' });
  expect(frames.length).toBeGreaterThan(3);
  expect(Math.max(...frames.map(f => f.overflow))).toBe(0);
  return frames;
}

for (const width of [1376, 390]) {
  test.describe('chat at ' + width + 'px', () => {
    test.use({ viewport: { width, height: 900 } });

    test('opening past history never paints an empty transcript before the messages arrive', async ({ page, project }) => {
      await page.goto(project);
      await choose(page, 'Review Index');
      const pane = page.getByTestId('transcript');
      await expect(pane).toContainText('Review index 103');
      const previous = await page.getByTestId('chat-tab').getAttribute('data-session-id');
      const frames = await observe(page, () => choose(page, 'Plan Launch'));
      await expect(pane).toContainText('Plan launch 379');
      const selected = frames.filter(frame => frame.id && frame.id !== previous);
      expect(selected.length).toBeGreaterThan(2);
      expect(selected.filter(f => !f.loading && !f.text), 'empty transcript during restoration').toEqual([]);
      expect(selected.some(f => f.text.includes('Review index'))).toBe(false);
      const first = selected.findIndex(f => f.text.includes('Plan launch 379'));
      expect(first).toBeGreaterThanOrEqual(0);
      const loaded = selected.slice(first);
      expect(loaded.every(f => f.text.includes('Plan launch 379') && !f.loading)).toBe(true);
      expect(new Set(loaded.map(f => f.last)).size, 'tail moved after the first paint').toBe(1);
    });

    test('returning to a cached conversation keeps its messages in place', async ({ page, project }) => {
      await page.goto(project);
      const transcript = page.getByTestId('transcript');
      await choose(page, 'Review Index');
      await expect(transcript).toContainText('Review index 103');
      const id = await page.getByTestId('chat-tab').getAttribute('data-session-id');
      await choose(page, 'Plan Launch');
      await expect(transcript).toContainText('Plan launch 379');
      const frames = await observe(page, () => choose(page, 'Review Index'));
      const selected = frames.filter(f => f.id === id);
      expect(selected.length).toBeGreaterThan(3);
      expect.soft(selected.filter(f => f.loading || !f.text.includes('Review index 103')),
        'blank or stale frame during a cached switch').toEqual([]);
      const visible = selected.filter(f => f.text.includes('Review index 103'));
      expect(visible.length).toBeGreaterThan(2);
      for (const key of ['last', 'folder', 'effort', 'connectors'] as const) {
        expect.soft(new Set(visible.map(f => f[key])).size, key + ' changed after messages appeared').toBe(1);
      }
      await expect(transcript).toContainText('Review index 103');
      await page.goBack();
      await expect(transcript).toContainText('Plan launch 379');
    });

    test('Create task releases space gradually and preserves the reading position', async ({ page, request, project }) => {
      await page.goto(project);
      await choose(page, 'Review Index');
      const pane = page.getByTestId('transcript');
      await expect(pane).toContainText('Review index 103');
      await propose(request, (await page.getByTestId('chat-tab').getAttribute('data-session-id'))!);
      const action = page.getByTestId('waiting-bar').getByRole('button', { name: 'Create task' });
      await expect(action).toBeVisible();
      await pane.hover();
      await page.mouse.wheel(0, -580);
      await expect(page.getByTestId('back-to-now')).toBeInViewport();
      await page.waitForTimeout(450);
      const frames = await observe(page, () => width === 390 ? action.click() : action.press('Enter'));
      await expect(action).toHaveCount(0);
      await expect(page.getByTestId('todo-panel')).toBeVisible();
      expect(frames.at(-1)!.bottom).toBeGreaterThan(frames[0].bottom);
      expect.soft(new Set(frames.map(f => f.bottom)).size, 'waiting bar disappeared in one step').toBeGreaterThan(2);
      expect.soft(new Set(frames.map(f => f.top)).size, 'checklist appeared in one step').toBeGreaterThan(2);
      expect.soft(new Set(frames.map(f => f.composer)).size, 'composer moved').toBe(1);
      expect(new Set(frames.map(f => f.y)).size, 'reading position changed').toBe(1);
    });
  });
}

test.describe('scrolling while the checklist opens', () => {
  test.use({ viewport: { width: 1376, height: 900 } });

  test('a wheel gesture during Create task moves the message by exactly the wheel distance', async ({ page, request, project }) => {
    await page.goto(project);
    await choose(page, 'Review Index');
    const pane = page.getByTestId('transcript');
    await expect(pane).toContainText('Review index 103');
    await propose(request, (await page.getByTestId('chat-tab').getAttribute('data-session-id'))!);
    const action = page.getByTestId('waiting-bar').getByRole('button', { name: 'Create task' });
    await expect(action).toBeVisible();
    await pane.hover();
    await page.mouse.wheel(0, -582);
    await expect(page.getByTestId('back-to-now')).toBeInViewport();
    await page.waitForTimeout(450);
    const frames = await observe(page, async () => {
      await action.press('Enter');
      await page.waitForFunction(() => document.querySelector('[data-testid="waiting-bar"]')?.closest('[inert]'));
      await page.mouse.wheel(0, -126);
    });
    const y = frames[0].y!;
    expect(frames.find(frame => frame.y !== y)!.bottom).toBeLessThan(frames.at(-1)!.bottom);
    expect([...new Set(frames.map(frame => frame.y))]).toEqual([y, y + 126]);
    await expect(page.getByTestId('todo-panel')).toBeVisible();
  });
});
