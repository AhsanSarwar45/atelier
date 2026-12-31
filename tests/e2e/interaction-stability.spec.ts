import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { chromium, expect, test as base, type Page } from '@playwright/test';

import { discardFixture } from './fixture-project';
import { SUBAGENT_AGENT, writeChatWithSubagent } from './fixture-record';

// Run with scripts/workbench-e2e.sh tests/e2e/interaction-stability.spec.ts.
// Sample real rectangles, including transforms and motion just after input.
// A layout shift score alone misses both.
const connected = process.env.CDP_URL ? base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
}) : base;

const test = connected.extend<{ project: string; root: string }>({
  root: async ({}, use) => {
    const run = process.env.WORKBENCH_E2E_RUN;
    if (!run) throw new Error('Start the isolated workbench first');
    const folder = join(run, randomUUID());
    try {
      await use(join(folder, 'Workshop'));
    } finally {
      discardFixture(folder);
    }
  },
  project: async ({ request, page, root }, use) => {
    mkdirSync(join(root, 'src'), { recursive: true });
    const git = (...args: string[]) => execFileSync('git', [
      '-c', 'core.hooksPath=/dev/null', '-c', 'commit.gpgsign=false', ...args,
    ], { cwd: root });
    let id: string | undefined;
    try {
      writeFileSync(join(root, 'README.md'), '# Workshop\n\nSpring plans\n');
      writeFileSync(join(root, 'src/index.js'), 'export const count = 0;\n');
      git('init', '-q', '-b', 'main');
      git('add', '.');
      git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'First draft');
      writeFileSync(join(root, 'src/index.js'), 'export const count = 1;\n');
      const made = await request.post('/api/projects', { data: { path: root, name: 'Workshop', isTest: true } });
      expect(made.status()).toBe(201);
      id = (await made.json()).id;
      await page.route(/\/api\/projects(\?[^/]*)?$/, route => {
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        return route.continue({ url: url.href });
      });
      await use('/project?id=' + id);
    } finally {
      if (id) expect((await request.delete('/api/projects/' + id)).ok()).toBe(true);
    }
  },
});

type Frame = { x: number; y: number; width: number; height: number };
type Monitor = Window & { movement?: { frames: (Frame | null)[][]; raf: number } };

async function track(page: Page, selectors: string[], action: () => Promise<unknown>) {
  await page.evaluate(selectors => {
    const state: NonNullable<Monitor['movement']> = { frames: [], raf: 0 };
    (window as Monitor).movement = state;
    const read = () => {
      state.frames.push(selectors.map(selector => {
        const node = document.querySelector(selector);
        if (!node?.getClientRects().length) return null;
        const { x, y, width, height } = node.getBoundingClientRect();
        return { x, y, width, height };
      }));
      state.raf = requestAnimationFrame(read);
    };
    read();
  }, selectors);
  await action();
  // Include the final resting frame and a possible late correction.
  await page.waitForTimeout(450);
  const frames = await page.evaluate(() => {
    const state = (window as Monitor).movement!;
    cancelAnimationFrame(state.raf);
    return state.frames;
  });
  await test.info().attach('frames', { body: JSON.stringify({ selectors, frames }), contentType: 'application/json' });
  await test.info().attach('screen', { body: await page.screenshot(), contentType: 'image/png' });
  expect(frames.length).toBeGreaterThan(2);
  return frames;
}

const byId = (name: string) => `[data-testid="${name}"]`;
const points = (frames: (Frame | null)[][]) => frames.flatMap(([box]) => box ? [box] : []);

for (const width of [390, 768, 1280]) {
  test(`matching projects stay in place at ${width}px`, async ({ page, project }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/');
    const link = page.locator('h3').filter({ hasText: 'Workshop' }).first();
    await expect(link).toBeVisible();
    await expect(page.locator('a[href*="' + project.split('=')[1] + '"]').first()).toBeAttached();
    await link.evaluate(node => node.setAttribute('data-track-card', ''));
    const search = page.getByLabel('Search projects');
    for (const text of ['W', '']) {
      const frames = await track(page, ['[data-track-card]'], () => search.fill(text));
      const boxes = points(frames);
      expect(boxes).toHaveLength(frames.length);
      expect(new Set(boxes.map(b => b.y)).size, 'filter moved the matching card').toBe(1);
    }
  });
}

test('a phone sheet opens and closes at the bottom edge', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/');
  const open = page.getByRole('button', { name: 'Add Project' });
  await expect(open).toBeVisible();
  await open.focus();
  const dialog = ['[role=dialog]'];
  const entering = points(await track(page, dialog, () => open.press('Enter')));
  expect(entering.length).toBeGreaterThan(0);
  const bottom = entering.at(-1)!;
  expect(bottom.y + bottom.height).toBe(844);
  const leaving = points(await track(page, dialog, () => page.keyboard.press('Escape')));
  expect(Math.min(...entering.concat(leaving).map(box => box.y)), 'sheet crossed its resting position').toBe(bottom.y);
  await expect(open).toBeFocused();
});

test('reduced motion keeps the sheet and drawers at their final positions', async ({ page, project }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/');
  const sheet = points(await track(page, ['[role=dialog]'], () => page.getByRole('button', { name: 'Add Project' }).click()));
  expect.soft(new Set(sheet.map(b => b.y)).size, 'sheet still moved').toBe(1);
  for (const tab of ['chat', 'files']) {
    await page.goto(project + '&tab=' + tab);
    const toggle = page.getByTestId(tab + '-rail-toggle');
    await expect(toggle).toBeVisible();
    await page.waitForTimeout(450);
    const boxes = points(await track(page, [byId(tab + '-rail')], () => toggle.click()));
    expect(boxes.at(-1)!.x).not.toBe(boxes[0].x);
    expect.soft(new Set(boxes.map(b => b.x)).size, tab + ' drawer still moved').toBe(2);
  }
});

test('hiding and showing the desktop chat list moves the content continuously', async ({ page, project }) => {
  await page.goto(project + '&tab=chat');
  await expect(page.getByTestId('new-chat')).toBeVisible();
  for (let i = 0; i < 2; i++) {
    const frames = await track(page, [byId('new-chat')], () => page.getByTestId('chat-rail-toggle').click());
    const x = points(frames).map(b => b.x);
    expect(x).toHaveLength(frames.length);
    expect.soft(new Set(x).size, 'chat list moved in a single step').toBeGreaterThan(2);
    expect(x).toEqual([...x].sort((a, b) => i ? a - b : b - a));
  }
});

test('grabbing the divider during opening starts at the visible width', async ({ page, project }) => {
  await page.goto(project + '&tab=chat');
  const toggle = page.getByTestId('chat-rail-toggle');
  const rail = page.getByTestId('chat-rail');
  const divider = page.getByTestId('left-panel-resizer');
  await expect(divider).toBeVisible();
  await toggle.click();
  await expect(rail).toHaveCSS('width', '0px');
  // Hold the handle at a reproducible point in the opening transition.
  await toggle.evaluate(async button => {
    if (!(button instanceof HTMLButtonElement)) throw new Error('Expected a chat list button');
    button.click();
    await new Promise(requestAnimationFrame);
    const panel = document.querySelector('[data-testid="chat-rail"]')!;
    const width = panel.getAnimations().find(a => a instanceof CSSTransition && a.transitionProperty === 'width')!;
    width.pause();
    width.currentTime = Number(width.effect!.getTiming().duration) * 0.7;
  });
  const shown = (await rail.boundingBox())!.width;
  expect(shown).toBeGreaterThan(208);
  expect(shown).toBeLessThan(288);
  const { x, y } = (await divider.boundingBox())!;
  await page.mouse.move(x + 3, y + 60);
  await page.mouse.down();
  const held = (await rail.boundingBox())!.width;
  await page.mouse.move(x + 23, y + 60);
  await page.mouse.up();
  expect(held).toBe(shown);
  expect((await rail.boundingBox())!.width).toBe(shown + 20);
});

test('narrowing a file search preserves the result height during the request', async ({ page, project }) => {
  await page.goto(project + '&tab=files');
  await page.getByTestId('files-open-search').click();
  const field = page.getByTestId('search-input');
  await field.fill('READM');
  await expect(page.getByTestId('search-file-path')).toHaveText('README.md');
  await page.waitForTimeout(350);
  const frames = await track(page, [byId('search-results')], async () => {
    const next = page.waitForResponse(r => r.url().includes('/api/fs/search?') && new URL(r.url()).searchParams.get('q') === 'README');
    await field.fill('README');
    await field.press('Enter');
    await expect(page.getByTestId('search-results')).toHaveAttribute('aria-busy', 'true');
    await next;
    await expect(page.getByTestId('search-results')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('search-file-path')).toHaveText('README.md');
  });
  expect(points(frames)).toHaveLength(frames.length);
  expect(new Set(points(frames).map(b => b.height)).size).toBe(1);
});

test('terminal maximize and restore interpolate and return to the same bounds', async ({ page, project }) => {
  await page.goto(project + '&tab=files');
  await page.getByTestId('open-terminal').click();
  const fill = page.getByTestId('terminal-window-fill');
  await expect(fill).toBeVisible();
  await page.waitForTimeout(450);
  const initial = await page.getByTestId('terminal-window').boundingBox();
  for (let i = 0; i < 2; i++) {
    const boxes = points(await track(page, [byId('terminal-window')], () => fill.click()));
    expect.soft(new Set(boxes.map(b => b.width)).size, 'terminal resized in a single step').toBeGreaterThan(2);
  }
  await expect(page.getByTestId('terminal-window')).toBeVisible();
  expect(await page.getByTestId('terminal-window').boundingBox()).toEqual(initial);
  await page.getByTestId('terminal-window-close').click();
});

test.describe('touchscreen with a floating terminal', () => {
  test.use({ hasTouch: true });

  test('the terminal title bar keeps its height while maximizing and restoring', async ({ page, project }) => {
    await page.goto(project + '&tab=files');
    await page.getByTestId('open-terminal').click();
    const fill = page.getByTestId('terminal-window-fill');
    await expect(fill).toBeVisible();
    await page.waitForTimeout(450);
    for (let i = 0; i < 2; i++) {
      const frames = await track(page, [byId('terminal-window'), byId('terminal-window-body')], () => fill.click());
      const offsets = frames.map(([panel, body]) => body!.y - panel!.y);
      expect(new Set(offsets).size).toBe(1);
    }
    await page.getByTestId('terminal-window-close').click();
  });
});

test('a task section moves the following row continuously', async ({ page }) => {
  await page.goto('/settings?section=task-types&tab=types');
  const trigger = page.getByRole('button', { name: 'Bug details', exact: true });
  await expect(trigger).toBeVisible();
  for (let i = 0; i < 2; i++) {
    const frames = await track(page, ['[aria-label="Feature details"]'], () => trigger.click());
    const rows = points(frames);
    expect(rows).toHaveLength(frames.length);
    expect.soft(new Set(rows.map(b => b.y)).size, 'following row jumped').toBeGreaterThan(2);
  }
});

test('a busy grid action keeps the other controls in place', async ({ page, project }) => {
  const grid = {
    projectId: project.split('=')[1], slug: 'camera', title: 'Camera', area: 'Camera', status: 'approved',
    template: null, rowSearch: null, approvedAt: 1, updatedAt: 1, discovery: null, percent: 0,
    counts: { counted: 2, proved: 0, gap: 1, stale: 1, unchecked: 0, na: 0 },
  };
  await page.route('**/api/workbench/grids/*/camera', route => route.fulfill({
    json: { grid, head: null, rows: [], columns: [], cells: [] },
  }));
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  await page.route('**/api/workbench/grid', async route => {
    await pending;
    await route.fulfill({ json: {} });
  });
  await page.goto(project + '&tab=tasks&view=grids&grid=camera');
  const action = page.getByTestId('grid-discover');
  await expect(action).toBeEnabled();
  try {
    const boxes = points(await track(page, [byId('grid-all-gaps')], () => action.click()));
    await expect(action).toHaveAttribute('aria-busy', 'true');
    expect(new Set(boxes.map(b => b.x)).size, 'spinner displaced the adjacent action').toBe(1);
  } finally {
    release();
    await expect(action).toBeEnabled();
  }
});

test('the tab label and close control move together', async ({ page, project }) => {
  await page.goto(project + '&tab=files');
  const row = (name: string) => page.getByTestId('files-tree-row').filter({ hasText: name }).first();
  await row('README.md').click();
  await page.getByTestId('open-file').first().dblclick();
  await row('src').click();
  await row('index.js').click();
  const tab = page.getByTestId('open-file').filter({ hasText: 'index.js' });
  await expect(page.getByTestId('open-file')).toHaveCount(2);
  await tab.focus();
  await page.waitForTimeout(350);
  const selector = byId('open-file') + '[data-path$="index.js"]';
  const frames = await track(page, [selector, '[aria-label="Close index.js"]'], () => page.keyboard.press('Alt+Shift+ArrowLeft'));
  await expect(page.getByTestId('open-file').first()).toHaveText('index.js');
  const offsets = frames.map(([label, close]) => close!.x - label!.x);
  expect(Math.max(...offsets) - Math.min(...offsets), 'the close control moved separately').toBeLessThan(0.01);
});

test('liking a video on one shelf keeps its other copy still', async ({ page }) => {
  const card = {
    id: 'rt:111', site: 'rutube', title: 'Spring plans', channel: 'Workshop', thumb: null, views: null,
    duration: 120, rating: 0, saved: true, watched: true, position: null, score: null, status: 'queued', scoring: false,
  };
  await page.route('**/api/settings/sift/enabled*', route => route.fulfill({ json: { enabled: true, error: null } }));
  await page.route('**/api/sift/status', route => route.fulfill({ json: {
    ready: true, paused: false, scoring: [], install: { state: 'ready' }, sources: {}, scored: 1, failed: 0, queued: 0, notice: null,
  } }));
  await page.route('**/api/sift/topics', route => route.fulfill({ json: [] }));
  await page.route('**/api/sift/videos?*', route => {
    const filter = new URL(route.request().url()).searchParams.get('filter');
    const items = filter === 'saved' || filter === 'watched' ? [card] : [];
    return route.fulfill({ json: { items, total: items.length } });
  });
  await page.route('**/api/sift/videos/*/prepare', route => route.fulfill({ json: {} }));
  await page.route('**/api/sift/videos/*', route => route.fulfill({ json: { ...card, rating: 1 } }));
  await page.goto('/sift?view=library');
  await expect(page.locator('[data-video-id]')).toHaveCount(2);
  await page.locator('section[aria-label=Watched] button[aria-label=Like]').focus();
  const marked = page.waitForResponse(r => r.request().method() === 'PATCH' && r.url().includes('/api/sift/videos/'));
  const frames = await track(page, ['section[aria-label=Saved] [data-video-id]'], () => page.keyboard.press('Enter'));
  expect((await marked).ok()).toBe(true);
  expect(points(frames)).toHaveLength(frames.length);
  expect(new Set(points(frames).map(b => b.y)).size, 'saved video moved to the watched shelf').toBe(1);
});


for (const width of [390, 1280]) {
  test(`saved panels and toolbars start in place at ${width}px`, async ({ page, project }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.addInitScript(() => {
      localStorage.setItem('workbench.right-rail', '0');
      localStorage.setItem('workbench.left-rail', '0');
      const records = new Map<string, number[]>();
      const watch = () => {
        for (const [name, axis] of [
          ['settings-section-task-types', 'y'], ['project-tabs', 'x'], ['chat-right-rail', 'width'],
          ['project-menu', 'x'], ['project-switch', 'width'],
        ] as const) {
          const node = document.querySelector(`[data-testid="${name}"]`);
          if (!node?.getClientRects().length) continue;
          const value = node.getBoundingClientRect()[axis];
          const previous = records.get(name) ?? [];
          if (value !== previous.at(-1)) records.set(name, [...previous, value]);
        }
        requestAnimationFrame(watch);
      };
      Object.assign(window, { panelPositions: records });
      requestAnimationFrame(watch);
    });
    for (const [route, ready, names] of [
      [project + '&tab=files', 'files-tree', ['chat-right-rail', 'project-tabs', 'project-switch', 'project-menu']],
      [project + '&tab=chat', 'new-chat', ['project-tabs', 'project-switch', 'project-menu']],
      ['/settings', 'settings-section-task-types', ['settings-section-task-types']],
    ] as const) {
      await page.goto(route);
      await expect(page.getByTestId(ready)).toBeAttached();
      await page.waitForTimeout(600);
      const positions = await page.evaluate(() => Object.fromEntries(
        (window as Window & { panelPositions?: Map<string, number[]> }).panelPositions!,
      ));
      for (const name of names) {
        if (name === 'chat-right-rail') {
          expect.soft(positions[name] ?? [0], 'the closed Git panel opened on load').toEqual([0]);
        } else {
          expect.soft(positions[name], name + ' moved after appearing').toHaveLength(1);
        }
      }
    }
  });
}

for (const viewer of ['subagent', 'watcher']) {
  test(`loading earlier ${viewer} history preserves every frame after reversing direction`, async ({ page, project, root }) => {
    const chat = writeChatWithSubagent({ cwd: root, sessionId: randomUUID(), card: 'wl-demo1' });
    let release!: () => void;
    const pending = new Promise<void>(resolve => { release = resolve; });
    try {
      await page.route('**/api/workbench/history?*', async route => {
        const query = new URL(route.request().url()).searchParams;
        if (!query.has('parent')) return route.fallback();
        const older = query.has('before');
        if (older) await pending;
        const items = Array.from({ length: 40 }, (_, index) => ({
          kind: 'message', id: (older ? 'past' : 'now') + index, role: 'assistant',
          text: 'Message ' + (index + (older ? 0 : 40)), images: [], done: true, parentId: query.get('parent'),
        }));
        await route.fulfill({ json: { items, cursor: older ? null : -41, hasOlder: !older } });
      });
      await page.route('**/api/workbench/watchers', async route => {
        const { action, before } = route.request().postDataJSON();
        if (action === 'list') return route.fulfill({ json: {
          watchers: [{ id: 'verify', name: 'Verification guard', status: 'idle', lastRun: null, warnings: 0, paused: false }],
        } });
        if (action !== 'runs') return route.fallback();
        if (before) await pending;
        const runs = Array.from({ length: 35 }, (_, index) => ({
          seq: (before ? 35 : 70) - index, at: '2026-12-16T12:17:32Z', trigger: 'timer', chat: 'chat', status: 'ok',
        }));
        await route.fulfill({ json: { runs, older: before ? null : 36 } });
      });
      await page.goto(project + '&tab=chat');
      await page.locator(`[data-external-id="${chat.sessionId}"]`).getByTestId('row-name').first().click();
      if (viewer === 'subagent') {
        await page.getByTestId('toggle-stopped-agents').click();
        await page.locator(`[data-agent="${SUBAGENT_AGENT}"]`).getByTestId('subagent-open').first().click();
      } else {
        await page.getByTestId('watcher-open-history').click();
      }
      const pane = page.getByTestId(viewer === 'subagent' ? 'agent-view-said' : 'watcher-history-scroll');
      await expect(pane).toHaveAttribute('data-can-load-older', 'true');
      await page.waitForTimeout(400);
      const move = (top: number) => pane.evaluate((el, y) => { el.scrollTop = y; }, top);
      await move(200);
      await expect.poll(() => pane.evaluate(el => el.scrollTop)).toBe(200);
      await move(16);
      await expect(pane.getByRole('status').filter({ hasText: 'Loading older' })).toBeAttached();
      await move(185);
      const marker = viewer === 'subagent' ? pane.getByText('Message 48', { exact: true }) : pane.locator('[data-seq="42"]');
      await expect(marker).toBeInViewport();
      await marker.evaluate(node => node.setAttribute('data-anchor', ''));
      const frames = await track(page, ['[data-anchor]'], async () => {
        release();
        await expect(pane).toHaveAttribute('data-can-load-older', 'false');
      });
      const boxes = points(frames);
      expect(boxes).toHaveLength(frames.length);
      expect(new Set(boxes.map(b => b.y)).size).toBe(1);
    } finally {
      release();
      chat.remove();
    }
  });
}
