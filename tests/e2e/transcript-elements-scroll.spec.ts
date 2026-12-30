import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { chromium, expect, test as base, type Page, type Route } from '@playwright/test';

import { quadrantPng } from './fixture-png';
import { discardFixture, makeFixtureProject } from './fixture-project';
import { writeLongChat } from './fixture-record';
import { widgetBlock, widgetSpecs, type ChatWidget } from '../../src/workbench/chat-widgets';
import { presentedId } from '../../src/workbench/presented';
import { inProgress, proposal, review } from '../../src/workbench/tasks/__tests__/card-states';

import type { TranscriptItem, TranscriptMessage, TranscriptTool } from '../../src/workbench/fold';

// scripts/workbench-e2e.sh tests/e2e/transcript-elements-scroll.spec.ts --workers=1
const test = process.env.CDP_URL ? base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
}) : base;

interface Example {
  name: string;
  items: TranscriptItem[];
  selector: string;
  expand?: string;
}

const byId = (id: string) => '[data-testid="' + id + '"]';
const message = (id: string, text: string, fields: Partial<TranscriptMessage> = {}): TranscriptMessage => ({
  kind: 'message', id, role: 'assistant', text, parentId: null, images: [], done: true, ...fields,
});

function example(name: string, item: TranscriptItem, testId: string, expand?: string): Example {
  return { name, items: [item], selector: byId(testId), expand };
}

const image = (size: number) => ({
  mime: 'image/png', alt: 'Four colored squares', dataUrl: 'data:image/png;base64,' + quadrantPng(size).toString('base64'),
});

function rows(): Example[] {
  const command = (id: string, fields: Partial<TranscriptTool> = {}): TranscriptTool => ({
    kind: 'tool', id, name: 'Bash', title: 'Run tests', status: 'ok', seconds: 3, summary: null,
    parentId: null, diff: null, input: { command: 'npm test' }, output: 'All tests passed.', ...fields,
  });
  const lines = Array.from({ length: 80 }, (_, i) => 'const value' + i + ' = ' + i + ';').join('\n');
  const note = (id: string): TranscriptItem => ({
    kind: 'note', id, rank: 'note', noteKind: 'retry', text: 'Retrying', body: 'Connection lost',
    family: 'waiting', audience: 'you',
  });
  const ask = { parentId: null, askedBy: null };
  const tests = [
    example('User message', message('user', 'What changed?', { role: 'user' }), 'user-message'),
    example('Long reply', message('long', 'Review the following changes.\n\n'.repeat(48)), 'assistant-message'),
    example('Streaming reply', message('stream', 'The first page is ready.', { done: false }), 'assistant-message'),
    example('Automated message', message('auto', 'Workflow moved to review', {
      role: 'user', from: { kind: 'workflow', label: 'Workflow moved to review' },
    }), 'automated-message', byId('automated-message-toggle')),
    { name: 'Code block', items: [message('code', '~~~ts\n' + lines + '\n~~~')], selector: 'pre' },
    { name: 'Markdown table', items: [message('table', '| File | Change |\n|---|---|\n| ' + 'src/long/path/'.repeat(15) + ' | Updated |')], selector: 'table' },
    example('Inline image', message('chip', 'Look here', { role: 'user', images: [{ ...image(110), at: 5 }] }), 'message-attachment-badge'),
    example('File link', message('path', 'Read [index.ts](/tmp/scroll-check/index.ts:40)'), 'markdown-file-link'),
    example('Single image', message('one', 'Screenshot', { role: 'user', images: [image(260)] }), 'message-image'),
    example('Image gallery', message('gallery', 'Screenshots', { role: 'user', images: [image(80), image(160), image(240)] }), 'attachment-grid'),
    example('File attachment', message('file', 'Read the log', { role: 'user', images: [
      { mime: 'text/plain', alt: 'build.log', dataUrl: 'data:text/plain;base64,b2s=', size: 2 },
    ] }), 'message-attachment'),
    example('Thinking', { kind: 'thinking', id: 'thinking', text: 'Checking the layout.\n'.repeat(20), done: true, parentId: null },
      'thinking-block', byId('thinking-toggle')),
    example('Command', command('command'), 'tool-row'),
    example('Expanded output', command('output', { output: lines }), 'tool-row', byId('tool-toggle')),
    example('Nested command', command('nested', { parentId: 'child', status: 'failed' }), 'subagent-tool-row'),
    example('Running command', command('running', { status: 'running', summary: 'Building', startedAt: Date.now() - 5000, output: null }), 'tool-doing-now'),
    example('Failed command', command('failed', { status: 'failed', output: 'Build failed.' }), 'tool-row', byId('tool-toggle')),
    example('Edit diff', command('diff', { name: 'Edit', title: 'Edit index.ts', input: { file_path: 'index.ts' },
      diff: { path: 'index.ts', before: lines, after: lines.replaceAll('value', 'number') } }), 'diff-view', byId('diff-expand')),
    example('Deferred edit', command('deferred', { name: 'Edit', detailsDeferred: true, ranKind: 'edit', output: null }), 'diff-view'),
    example('Image result', command('screenshot', { name: 'Read', title: 'Read chart.png', images: [image(200)] }), 'attachment-grid'),
    example('File location', command('location', { locations: [{ path: 'index.ts', line: 20 }] }), 'tool-locations'),
    example('Published plan', { ...ask, kind: 'plan', id: 'published', markdown: '1. Ship the update', actions: [],
      status: 'proposed', actionId: null, feedback: null }, 'plan-card'),
    example('Grouped notes', note('retry-1'), 'note-row', byId('note-toggle')),
    example('App notice', { kind: 'notice', id: 'memory', text: 'Compacted', family: 'memory', audience: 'you' }, 'note-row'),
    example('Provider notice', { kind: 'provider_message', id: 'limit', signal: {
      id: 'limit', kind: 'rate_limit', scope: 'session', phase: 'active', severity: 'warning', detail: 'Limit reached',
    } }, 'note-row'),
  ];
  tests.find(item => item.name === 'Grouped notes')!.items.push(note('retry-2'));
  for (const answered of [false, true]) {
    const state = answered ? 'Answered' : 'Pending';
    tests.push(
      example(state + ' permission', {
        ...ask, kind: 'ask', id: 'permission-' + state, title: 'Run the tests', toolName: 'Bash',
        options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }], chosen: answered ? 'allow' : null,
      }, 'permission-card'),
      example(state + ' question', {
        ...ask, kind: 'question', id: 'question-' + state, blocking: true,
        questions: [{ id: 'target', header: 'Target', prompt: 'Which version?', selection: 'single',
          options: [{ id: 'a', label: 'Latest' }, { id: 'b', label: 'Previous' }], allowCustom: true, secret: false }],
        answers: answered ? [{ questionId: 'target', optionIds: ['a'] }] : null,
      }, 'question-card'),
      example(state + ' plan', {
        ...ask, kind: 'plan', id: 'plan-' + state, markdown: '1. Update the interface\n2. Run the tests',
        actions: [{ id: 'approve', kind: 'approve', label: 'Approve' }], status: answered ? 'approved' : 'proposed',
        actionId: answered ? 'approve' : null, feedback: null,
      }, 'plan-card'),
    );
  }
  return tests;
}

function visual(name: string, value: unknown, selector?: string, expand?: string): Example {
  const text = widgetBlock(value);
  if (!text) throw new Error('Invalid widget fixture ' + name);
  const widgets = widgetSpecs(text);
  const widget = widgets[0]!;
  return {
    name, items: [message('widget-' + name, text, { widgets })],
    selector: selector ?? '[data-widget="' + widget.type + '"]', expand,
  };
}

function cards(projectId: string): Example[] {
  const grid = { projectId, slug: 'release', title: 'Release checks' };
  const presented = (id: string, title: string, widget: ChatWidget): TranscriptTool => ({
    kind: 'tool', id, title, name: 'Bash', parentId: null, input: { command: title }, status: 'ok',
    seconds: 1, summary: null, diff: null, output: widgetBlock(widget), presented: [widget],
  });
  return [
    { name: 'Table from presenter', items: [presented('show-table', 'atelier tool present widget', {
      type: 'table', columns: ['Name', 'Value'], rows: [['Tests', '12']],
    })], selector: '[data-widget="table"]' },
    example('Task replacing command', presented('start-task', 'atelier task start', {
      type: 'task', event: 'start', task: { ...review, projectId },
    }), 'task-event'),
    visual('Task proposal', { type: 'task', event: 'propose', proposal: { ...proposal, projectId } }, byId('task-proposal')),
    visual('Task', { type: 'task', event: 'create', task: { ...inProgress, projectId } }, byId('task-card')),
    visual('Task review', { type: 'task', event: 'create', task: { ...review, projectId } }, byId('task-card')),
    visual('Task event', { type: 'task', event: 'start', task: { ...inProgress, projectId } }, byId('task-event')),
    visual('Task types', { type: 'taskTypes', projectId, scope: 'project', change: 'edit', summary: 'Checks updated' }, byId('task-types-card')),
    visual('Grid', { type: 'grid', event: 'draft', grid }, byId('grid-card')),
    visual('Grid template', { type: 'grid', event: 'template', template: { name: 'Release', columns: [] } }, byId('grid-card')),
    visual('Grid audit', { type: 'grid', event: 'audit', grid, audit: { passed: 5, reopened: 1,
      cells: [{ row: 'build', col: 'linux', reason: 'Changed' }] } }, byId('grid-card'), byId('grid-card-toggle')),
    visual('Grid cell', { type: 'grid', event: 'prove', grid, cell: { row: 'build', col: 'linux', state: 'proved' } },
      byId('grid-card'), byId('grid-card-toggle')),
    visual('Grid search', { type: 'grid', event: 'discover', grid: { ...grid, discovery: { ok: true, added: ['build'] } } },
      byId('grid-card'), byId('grid-card-toggle')),
    visual('Root access', { type: 'root-grant', id: 'scroll-test' }, byId('root-grant-line')),
    visual('App control', { type: 'control', control: 'section.appearance' }),
    visual('Inline settings', { type: 'control', control: 'setting', params: { group: 'new-chat' } }),
  ];
}

async function visuals(page: Page): Promise<Example[]> {
  const assets = new Map<string, { body: Buffer; contentType: string }>();
  function add(ext: string, body: Buffer, contentType: string) {
    const asset = (assets.size + 1).toString(16).padStart(64, '0') + ext;
    assets.set(asset, { body, contentType });
    return asset;
  }
  const before = { asset: add('.png', quadrantPng(220), 'image/png'), alt: 'Original' };
  const after = { asset: add('.png', quadrantPng(320), 'image/png'), alt: 'Updated' };
  await page.route('**/api/presentation-assets/*', route => {
    const data = assets.get(new URL(route.request().url()).pathname.split('/').pop()!);
    return data ? route.fulfill(data) : route.continue();
  });
  const movie = execFileSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=240x160:rate=10',
    '-t', '1', '-an', '-c:v', 'libvpx', '-f', 'webm', 'pipe:1']);
  const src = new URL('/scroll.webm', process.env.BEADS_E2E_URL!).href;
  await page.route(src, route => route.fulfill({ body: movie, contentType: 'video/webm' }));
  const illustration = new URL('/scroll.png', process.env.BEADS_E2E_URL!).href;
  await page.route(illustration, route => route.fulfill({ body: quadrantPng(160), contentType: 'image/png' }));
  const tests = [
    example('Markdown image', message('illustration', '![Preview](' + illustration + ')'), 'markdown-image'),
    { name: 'Video result', selector: 'video[controls]', items: [{ kind: 'tool', id: 'video-result', name: 'Read',
      title: 'Preview', status: 'ok', seconds: 1, parentId: null, input: {}, summary: null, diff: null, output: null,
      media: [{ mime: 'video/webm', alt: 'Demo', dataUrl: src }] }] } as Example,
    visual('Metrics', { type: 'metrics', items: [{ label: 'Latency', value: '12 ms', trend: 'down' }] }),
    visual('Progress', { type: 'progress', items: [{ label: 'Completed', value: 3, max: 5 }] }),
    visual('Timeline', { type: 'timeline', items: [{ label: 'Build', status: 'done' }, { label: 'Test', status: 'current' }] }),
    visual('Table', { type: 'table', columns: ['Step', 'Time'], rows: [['Build', '30 s'], ['Test', '10 s']] }),
    visual('Video', { type: 'video', src }, 'video[controls]'),
    visual('Image', { type: 'image', ...after }, 'img'),
    visual('Comparison', { type: 'image_compare', mode: 'side_by_side', before, after }, byId('image-comparison')),
    visual('Wipe', { type: 'image_compare', mode: 'wipe', before, after }, byId('comparison-divider')),
  ];
  for (const chart of ['bar', 'line']) {
    tests.push(visual(chart, { type: 'chart', chart, series: [{ name: 'Seconds' }],
      data: [{ label: 'Build', values: [30] }, { label: 'Test', values: [10] }] },
    '[data-widget="chart"]', 'button:has-text("View data")'));
  }
  for (const layout of ['flow', 'sequence', 'cycle', 'layers']) {
    tests.push(visual('Explainer ' + layout, { type: 'explainer', layout, title: 'Request',
      nodes: [{ id: 'a', label: 'Client' }, { id: 'b', label: 'Server' }],
      edges: [{ from: 'a', to: 'b' }], steps: [{ label: 'Send', active: ['a'] }, { label: 'Receive', active: ['b'] }],
    }, '[data-widget="explainer"]', 'button[aria-label^="Step 2"]'));
  }
  const fixture = (name: string) => JSON.parse(readFileSync(join(__dirname, '../fixtures', name + '.json'), 'utf8'));
  const artifacts = [
    fixture('mesh-torus'), fixture('render-filter'), fixture('legacy-scene'),
    { version: 1, kind: 'mermaid', title: 'Sequence', source: 'sequenceDiagram\nClient->>Server: Request\nServer->>Client: Reply' },
    { version: 1, kind: 'composition', title: 'Status', width: 800, height: 450, html: '<main>Review</main>' },
    { version: 1, kind: 'flow', title: 'Network', direction: 'RIGHT',
      nodes: [{ id: 'a', label: 'Client' }, { id: 'b', label: 'Server' }], edges: [{ id: 'ab', from: 'a', to: 'b' }] },
    { version: 1, kind: 'mockup', title: 'Review', initialScreen: 'summary', viewport: { width: 1200, height: 760 },
      screens: [{ id: 'summary', title: 'Summary', components: [{ id: 'main', type: 'heading', text: 'Review changes' }] }] },
  ];
  for (const artifact of artifacts) {
    const asset = add('.artifact.json', Buffer.from(JSON.stringify(artifact)), 'application/json');
    tests.push(visual(artifact.kind, { type: 'artifact', kind: artifact.kind, title: artifact.title, asset },
      byId(artifact.kind + '-artifact')));
  }
  return tests;
}

async function externalData(page: Page, projectId: string) {
  await page.route('**/api/workbench/task-proposals/**', route => route.fulfill({ json: { proposal: { ...proposal, projectId } } }));
  await page.route('**/api/workbench/grids/*/release', route => route.fulfill({ json: {
    grid: { projectId, slug: 'release', title: 'Release checks' }, rows: [], columns: [], cells: [],
  } }));
  await page.route('**/api/workbench/grids/*/release/cells/**', route => route.fulfill({ json: {
    cell: { state: 'proved', proofSummary: 'Build passed' }, row: { name: 'Build' }, column: { name: 'Linux' },
  } }));
  await page.route('**/api/workbench/tool?*', route => route.fulfill({ json: {
    input: {}, output: null, diff: { path: 'index.ts', before: 'const a = 1;', after: 'const a = 2;' },
  } }));
  const tasks = [inProgress, review].map(task => ({ ...task, projectId }));
  await page.route(/\/api\/workbench\/tasks\?/, route => route.fulfill({ json: { projectId, tasks } }));
  await page.route(/\/api\/workbench\/tasks\/[^/]+\/\d+$/, route => {
    const number = Number(route.request().url().split('/').pop());
    return route.fulfill({ json: { task: tasks.find(task => task.number === number), events: [] } });
  });
  await page.route('**/api/workbench/command', route => {
    const type = route.request().postDataJSON()?.type;
    if (type === 'worktrees.list') return route.fulfill({ json: { trees: [] } });
    if (type === 'mcp.list') return route.fulfill({ json: { places: [], servers: [{
      id: 'example', name: 'Example', source: 'account', from: 'Account', actions: ['signIn'],
      path: '', enabled: true, transport: 'http', auth: 'notSignedIn', url: 'https://example.invalid',
    }] } });
    if (type === 'extensions.list') return route.fulfill({ json: { kinds: [{
      kind: 'plugins', label: 'Plugins', items: [{ id: 'example', name: 'Example', path: '', enabled: true }],
    }] } });
    if (type !== 'sudo.status') return route.continue();
    return route.fulfill({ json: { id: 'scroll-test', title: 'Review access', why: 'Fixture', state: 'expired',
      minutes: 10, scope: 'listed', rollback: 'undo', files: [], services: [], changes: [],
      packages: { install: [], reinstall: [], remove: [] } } });
  });
}

// Feed a full page through the normal pagination endpoint. The row under test
// sits near the top so the next page loads while it is still on screen.
function history(entry: Example, index: number) {
  const items: TranscriptItem[] = Array.from({ length: 40 - entry.items.length }, (_, i) =>
    message('context-' + index + '-' + i, 'Context ' + index + ' · ' + i));
  items.splice(3, 0, ...entry.items);
  return { items, cursor: 10000 - index * 40, hasOlder: true };
}

async function startWatch(page: Page, key: string, child: string) {
  await page.evaluate(({ key, child }) => {
    const pane = document.querySelector<HTMLElement>('[data-testid="transcript"]')!;
    const selector = '[data-transcript-key="' + CSS.escape(key) + '"]';
    const top = () => pane.querySelector(selector)?.querySelector(child)?.getBoundingClientRect().top;
    const start = top()!;
    const frames: Array<number | null> = [];
    let id = 0;
    const sample = () => {
      const current = top();
      frames.push(current === undefined ? null : current - start);
      id = requestAnimationFrame(sample);
    };
    sample();
    Object.assign(window, { stopTracking: () => {
      cancelAnimationFrame(id);
      return frames.filter((value, i) => value !== frames[i - 1]);
    } });
  }, { key, child });
}

async function activeState(row: import('@playwright/test').Locator) {
  return row.evaluate(el => ({
    open: Array.from(el.querySelectorAll('[aria-expanded=true]')).length,
    step: el.querySelector('[aria-current=step]')?.getAttribute('aria-label'),
    slider: el.querySelector('[role=slider]')?.getAttribute('aria-valuenow'),
    output: Boolean(el.querySelector('[data-testid=tool-output]')),
    scroll: Array.from(el.querySelectorAll('.overflow-auto')).map(node => node.scrollTop).filter(Boolean),
    details: Boolean(el.querySelector('[data-testid=note-body], [data-testid=automated-message-full]')),
  }));
}

const stopWatch = (page: Page) => page.evaluate(() =>
  (window as unknown as { stopTracking(): Array<number | null> }).stopTracking());

function checkCoverage(cases: Example[]) {
  const kinds: Record<TranscriptItem['kind'], boolean> = {
    message: true, thinking: true, tool: true, ask: true, question: true, plan: true,
    note: true, notice: true, provider_message: true,
  };
  const widgets: Record<ChatWidget['type'], boolean> = {
    metrics: true, chart: true, progress: true, timeline: true, table: true, video: true,
    image: true, image_compare: true, artifact: true, explainer: true, control: true,
    'root-grant': true, task: true, taskTypes: true, grid: true,
  };
  const items = cases.flatMap(entry => entry.items);
  expect(new Set(items.map(item => item.kind))).toEqual(new Set(Object.keys(kinds)));
  const types = items.flatMap(item => item.kind === 'message' ? item.widgets?.map(widget => widget.type) ?? [] : []);
  expect(new Set(types)).toEqual(new Set(Object.keys(widgets)));
}

for (const [width, height] of [[390, 844], [768, 1024], [1024, 768], [1280, 800], [1440, 850], [1920, 1080]] as const) {
  test('transcript elements stay in place at ' + width, async ({ page, request }) => {
    test.setTimeout(180_000);
    const run = process.env.WORKBENCH_E2E_RUN!;
    expect(run).toBeTruthy();
    const folder = join(run, 'elements-' + width);
    const project = join(folder, 'project');
    mkdirSync(folder, { recursive: true });
    makeFixtureProject(project, join(folder, 'reports'));
    const response = await request.post('/api/projects', { data: { name: 'Scroll checks ' + width, path: project } });
    expect(response.status()).toBe(201);
    const { id } = await response.json();
    const chat = writeLongChat({ cwd: project, sessionId: randomUUID(), count: 120 });
    let pending: Route | undefined;
    const problems = new Set<string>();
    page.on('pageerror', error => problems.add(error.message));
    page.on('response', r => {
      if (r.status() >= 400) {
        const type = r.request().postDataJSON()?.type ?? '';
        problems.add(r.status() + ' ' + new URL(r.url()).pathname + ' ' + type);
      }
    });
    try {
      await externalData(page, id);
      const cases = [...rows(), ...cards(id), ...await visuals(page)];
      const providers = await request.post('/api/workbench/command', { data: { type: 'providers.list' } });
      const available = (await providers.json()).providers as { provider: string; can: Record<string, boolean> }[];
      for (const [control, can] of [['account', 'accounts'], ['mcp.server', 'mcp'], ['plugin', 'plugins']] as const) {
        const provider = available.find(info => info.can[can])?.provider;
        expect(provider, control).toBeTruthy();
        const params = control === 'account' ? { provider } : { provider, id: 'example' };
        cases.push(visual(control, { type: 'control', control, params }, '[data-control="' + control + '"]'));
      }
      checkCoverage(cases);
      await page.setViewportSize({ width, height });
      await page.route('**/api/workbench/history?*', route => { pending = route; });
      await page.goto('/project?id=' + id + '&tab=chat');
      if (width < 768) await page.getByTestId('chat-rail-toggle').click();
      await page.locator('[data-external-id="' + chat.sessionId + '"]').getByTestId('row-name').click();
      if (width === 768) await page.getByTestId('chat-rail-toggle').click();
      const transcript = page.getByTestId('virtual-transcript');
      const pane = page.getByTestId('transcript');
      await expect(transcript).toHaveAttribute('data-loaded-items', '40');
      await pane.hover();
      await page.mouse.wheel(0, -10000);

      async function insert(index: number) {
        await expect.poll(() => Boolean(pending), { intervals: [20, 50] }).toBe(true);
        const route = pending!;
        pending = undefined;
        await route.fulfill({ json: history(cases[index] ?? example('End', message('end', 'Earlier messages'), 'assistant-message'), index) });
        await expect(transcript).toHaveAttribute('data-loaded-items', String(40 * (index + 2)), { timeout: 4000 });
      }

      const results = [];
      await insert(0);
      for (const [index, entry] of cases.entries()) {
        await pane.evaluate(el => { el.scrollTop = 0; });
        const item = entry.items[0]!;
        const kind = ['note', 'notice', 'provider_message'].includes(item.kind) ? 'machine' : item.kind;
        const key = item.kind === 'tool' && item.presented?.length ? 'message:' + presentedId(item.id) : kind + ':' + item.id;
        const row = pane.locator('[data-transcript-key="' + key + '"]');
        const element = row.locator(entry.selector).first();
        let height = 0;
        let state: Awaited<ReturnType<typeof activeState>> | undefined;
        const evidence = ['Edit diff', 'Thinking', 'bar', 'Explainer sequence'].includes(entry.name);
        const result = { name: entry.name, reset: false, resized: 0, loaded: false, input: [] as Array<number | null>, history: [] as Array<number | null>, error: '' };
        results.push(result);
        try {
          await element.waitFor({ state: 'visible', timeout: 1800 });
          if (entry.name === 'account') await expect(row.getByTestId('accounts-settings')).toBeVisible();
          if (entry.name === 'mcp.server') await expect(row.getByRole('button', { name: 'Sign in' })).toBeVisible();
          if (entry.name === 'plugin') await expect(row.getByRole('switch')).toBeChecked();
          if (entry.expand) {
            const button = row.locator(entry.expand).first();
            await button.click({ timeout: 1200 });
          }
          if (entry.name === 'Wipe') await row.getByRole('slider').press('ArrowRight');
          // Start measuring after the opening animation. Watch the entire
          // transition if the diff reopens when history arrives.
          await page.waitForTimeout(entry.expand || entry.selector === byId('diff-view') ? 350 : 85);
          await expect(element).toBeInViewport({ timeout: 800 });
          if (entry.name === 'Expanded output' || entry.name === 'Edit diff') {
            const inner = row.locator('.overflow-auto').filter({ has: page.locator('pre,table') }).last();
            await inner.hover({ timeout: 1000 });
            const outer = await pane.evaluate(el => el.scrollTop);
            await page.mouse.wheel(0, 96);
            await expect.poll(() => inner.evaluate(el => el.scrollTop), { timeout: 800 }).toBe(96);
            expect(await pane.evaluate(el => el.scrollTop)).toBe(outer);
          }
          height = await row.evaluate(el => el.getBoundingClientRect().height);
          state = await activeState(row);
          result.loaded = true;
          const rect = (await pane.boundingBox())!;
          await page.mouse.move(rect.x + 14, rect.y + 75);
          await startWatch(page, key, entry.selector);
          await page.mouse.wheel(0, 64);
          await page.waitForTimeout(80);
          await page.mouse.wheel(0, -32);
          await page.waitForTimeout(80);
          result.input = await stopWatch(page);
          await expect(element).toBeInViewport({ timeout: 800 });
          await expect.poll(() => Boolean(pending), { intervals: [20, 50] }).toBe(true);
          if (evidence) await page.screenshot({ path: test.info().outputPath(entry.name + '-before.png') });
          await startWatch(page, key, entry.selector);
        } catch (error) {
          result.error = String(error).slice(0, 140);
        }
        if (result.error && !pending) await page.mouse.wheel(0, -10000);
        await insert(index + 1);
        await page.waitForTimeout(entry.selector === byId('diff-view') ? 360 : 120);
        if (!result.error) {
          result.history = await stopWatch(page);
          const current = await row.evaluateAll(elements => elements[0]?.getBoundingClientRect().height);
          if (current === undefined) result.error = 'Row disappeared after history loaded';
          else {
            result.resized = current - height;
            result.reset = JSON.stringify(state) !== JSON.stringify(await activeState(row));
          }
        }
        if (evidence || entry.name === 'Metrics' || result.error || result.resized || result.reset) {
          await page.screenshot({ path: test.info().outputPath(entry.name + '.png') });
        }
        // eslint-disable-next-line no-console
        console.log('SCROLL', width, JSON.stringify(result));
      }
      expect.soft([...problems]).toEqual([]);
      expect.soft(results.filter(result => result.resized || result.reset).map(result => result.name)).toEqual([]);
      expect.soft(results.filter(result => result.error)).toEqual([]);
      expect.soft(results.filter(result => JSON.stringify(result.input) !== '[0,-64,-32]').map(result => result.name)).toEqual([]);
      expect(results.filter(result => JSON.stringify(result.history) !== '[0]').map(result => result.name)).toEqual([]);
    } finally {
      await pending?.abort().catch(() => {});
      chat.remove();
      await request.delete('/api/projects/' + id);
      discardFixture(folder);
    }
  });
}
