
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { discardFixture, makeFixtureProject } from './fixture-project';
import { foldAll } from '../../src/workbench/fold';

import type { WbpEvent } from '../../src/workbench/protocol';

/**
 * A file named in a message's words is a badge, and so is one quoted in
 * backticks on its own; one inside a command, a fenced block or on a row is a
 * link (bw-un8y.1, bw-1e2e.1, bw-lolf.1, bw-e2cg2.1).
 *
 * One chat carries both sides, because the whole rule is where the line is
 * drawn. The message names files every way an agent writes them — in a
 * sentence, quoted in backticks, inside a command it quoted, and in a fenced
 * block — and all of them are files. The sentence and the lone quoted name draw
 * a badge; a name inside a command or a block stays the link. The activity rows
 * above it name files too, and those stay the plain link as well.
 *
 * The chat has moved into a subfolder by the time it answers, as an agent that
 * `cd`s does, and still names one file from the top of the project: that one
 * is found from the project's folder.
 *
 * Disk is answered here rather than by the machine running this, so the message
 * can name files without any of them having to exist on the runner — the same
 * stand-in `chat-paths.spec.ts` uses.
 *
 * Set PATH_BADGE_BEFORE to take the screenshot without checking anything: that is
 * how the "before" half of this change's evidence was taken, against a copy of
 * the app that had not been changed yet and so could not pass the checks.
 */

const CHAT = 'a-file-in-a-message-fixture';

test('a file in a message is a badge, and one on a row stays a link', async ({ page, request }) => {
  // Tall enough that both rows and the whole message are in one frame: the
  // screenshot is the evidence, and a row scrolled off it proves nothing.
  await page.setViewportSize({ width: 1100, height: 900 });
  const run = join(process.cwd(), 'tests', '.workbench-run-path-badge');
  const projectPath = makeFixtureProject(join(run, 'project'), join(run, 'reporting'));
  const edited = join(projectPath, 'src', 'sessions.ts');
  mkdirSync(join(projectPath, 'src'), { recursive: true });
  writeFileSync(edited, Array.from({ length: 80 }, (_, i) => `line ${i + 1}`).join('\n'));

  const body = join(projectPath, 'PR_BODY.md');
  const renderer = join(projectPath, 'src', 'markdown-body.tsx');
  writeFileSync(body, '# The pull request\n');
  writeFileSync(renderer, Array.from({ length: 140 }, (_, i) => `// line ${i + 1}`).join('\n'));
  // A file that is not part of the project: it opens in the quick view (bw-lolf.2).
  const outside = join(run, 'elsewhere', 'outside-notes.txt');
  mkdirSync(join(run, 'elsewhere'), { recursive: true });
  writeFileSync(outside, 'kept outside the project\nsecond line\n');
  // Where the chat stood last, and a file named from the project's top.
  const subfolder = join(projectPath, 'services', 'api');
  mkdirSync(join(subfolder, 'scripts'), { recursive: true });
  const script = join(subfolder, 'scripts', 'restore.js');
  writeFileSync(script, '// restore\n');
  // A scratch file in the temp folder, outside home: it opens read-only too.
  const scratch = mkdtempSync(join(tmpdir(), 'bw-vxhal-'));
  const temp = join(scratch, 'export.csv');
  writeFileSync(temp, 'kept in the temp folder\n');
  const text = [
    `Written outside the repo, so it stays out of git: ${body} is where it went.`,
    '',
    `Notes kept elsewhere: \`cat ${outside}\``,
    '',
    `Quoted on its own: \`${renderer}\` is the renderer.`,
    '',
    'Written from the top of the project: `services/api/scripts/restore.js`.',
    '',
    `The export is in \`${temp}\`.`,
    '',
    `Use it with \`gh pr create -F ${body}\` when you are ready.`,
    '',
    'And the line it is on:',
    '',
    '```',
    `sed -n 132p ${renderer}`,
    '```',
  ].join('\n');

  const base = { sessionId: CHAT, at: new Date(0).toISOString() };
  const events: WbpEvent[] = [
    { ...base, seq: 1, type: 'session.started', provider: 'claude', externalId: 'fixture', model: 'opus', cwd: subfolder, permissionMode: 'on-request' },
    { ...base, seq: 2, type: 'tool.started', toolCallId: 'ran', name: 'Bash', input: { command: `sed -n 132p ${renderer}` }, title: `Read a file in ${projectPath}`, parentToolCallId: null },
    { ...base, seq: 3, type: 'tool.completed', toolCallId: 'ran', ok: true, output: 'line 132' },
    { ...base, seq: 4, type: 'tool.started', toolCallId: 'edit', name: 'Edit', input: { file_path: edited }, title: `Changed ${edited}`, parentToolCallId: null },
    { ...base, seq: 5, type: 'diff', toolCallId: 'edit', path: edited, before: 'line 72\nline 73', after: 'line 72\nchanged line 73', line: 73 },
    { ...base, seq: 6, type: 'tool.completed', toolCallId: 'edit', ok: true, output: 'Done' },
    { ...base, seq: 7, type: 'message.started', messageId: 'answer', role: 'assistant' },
    { ...base, seq: 8, type: 'text.delta', messageId: 'answer', text },
    { ...base, seq: 9, type: 'message.completed', messageId: 'answer' },
    { ...base, seq: 10, type: 'session.state', state: 'idle', label: 'Ready' },
  ];
  const snapshot = foldAll(events);

  // Every address inside the fixture project is a real file, and nothing else is.
  await page.route('**/api/fs/exists?*', async (route) => {
    const asked = new URL(route.request().url()).searchParams.get('path') ?? '';
    await route.fulfill({ contentType: 'application/json', body: JSON.stringify({ exists: asked.startsWith(projectPath) }) });
  });

  await page.addInitScript(({ chat, view }) => {
    class FixtureSocket {
      static OPEN = 1;
      static CLOSED = 3;
      readyState = FixtureSocket.OPEN;
      onmessage: ((event: MessageEvent) => void) | null = null;
      constructor(url: string) {
        if (new URL(url).searchParams.get('chat') === chat) setTimeout(() => this.onmessage?.(new MessageEvent('message', {
          data: JSON.stringify({ tag: 'chat.snapshot', scope: chat, data: JSON.stringify(view) }),
        })), 0);
      }
      close() { this.readyState = FixtureSocket.CLOSED; }
      send() {}
    }
    Object.defineProperty(window, 'WebSocket', { value: FixtureSocket, configurable: true });
  }, { chat: CHAT, view: snapshot });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [{ sessionId: CHAT, externalId: 'fixture', provider: 'claude', title: 'Files in a message', name: 'Files in a message', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: projectPath, runningElsewhere: false, externalSession: null }] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { sessionId: CHAT, origin: 'terminal', provider: 'claude', externalId: 'fixture', runningElsewhere: false, externalSession: null, title: 'Files in a message', cwd: subfolder } }));

  let project: { id: string } | null = null;
  try {
    const made = await request.post('/api/projects', { data: { name: 'File badge fixture', path: projectPath, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    project = await made.json();
    await page.goto(`/project?id=${project!.id}&tab=chat`);
    await page.getByTestId('restore-row').filter({ hasText: 'Files in a message' }).getByTestId('row-name').click();
    await expect(page.getByText('Written outside the repo')).toBeVisible();

    // Nothing but a message draws a badge, so the whole conversation is the
    // scope: a badge found anywhere in it came from the words.
    const message = page.locator('[data-testid="transcript"]');

    // Disk is asked over the wire and the chips appear when it answers, so the
    // image waits for them however it is being drawn. Without this the
    // "before" frame was taken mid-answer and showed plain words that the copy
    // it was proving would have chipped a moment later.
    await expect
      .poll(async () => message.locator('[data-testid="path-chip"]').count(), { timeout: 30_000 })
      .toBeGreaterThan(0);

    if (!process.env.PATH_BADGE_BEFORE) {
      // Files named every way an agent writes them, and all are files. The one
      // in the sentence and the two quoted on their own are badges; the three
      // inside a command or a block are the dotted-underline link.
      await expect.poll(async () => message.locator('[data-path-look="badge"]').count(), { timeout: 30_000 }).toBe(4);
      await expect(message.locator(`[data-path-look="badge"][data-path-mention="${temp}"]`)).toHaveCount(1);
      await expect(message.locator('[data-path-look="badge"][data-file-kind="text"]')).toHaveCount(1);
      await expect(message.locator(`[data-path-look="badge"][data-path-mention="${renderer}"]`)).toHaveCount(1);
      await expect(message.locator(`[data-path-look="badge"][data-path-mention="${script}"]`)).toHaveCount(1);
      await expect(message.locator('code [data-path-look="link"]')).toHaveCount(3);
      expect(await message.locator('code [data-path-look="badge"], pre [data-path-look="badge"]').count(), 'code drew a badge').toBe(0);
      // The quoted command is still a command: only the name became a link.
      const command = message.locator('code', { hasText: 'gh pr create' }).first();
      await expect(command).toHaveText(`gh pr create -F ${body}`);
      await expect(command.locator('[data-path-look="link"]')).toHaveCount(1);

      // And the rows above it, which are not a sentence, keep the plain link.
      const rows = page.locator('[data-testid="tool-row"]');
      await expect.poll(async () => rows.locator('[data-path-look="link"]').count(), { timeout: 30_000 }).toBeGreaterThan(0);
      expect(await rows.locator('[data-path-look="badge"]').count(), 'a row drew a file as a badge').toBe(0);
    }

    await page.screenshot({
      path: process.env.PATH_BADGE_SCREENSHOT || 'tests/results/bw-1e2e-after.png',
      fullPage: false,
    });

    if (!process.env.PATH_BADGE_BEFORE) {
      // A file outside the project opens in the quick view, not the desktop.
      await message.locator(`[data-path-mention="${outside}"]`).click();
      const quick = page.getByTestId('path-quick-view');
      await expect(quick).toBeVisible();
      await expect(quick).toHaveAttribute('data-path', outside);
      await expect(quick.getByText('kept outside the project')).toBeVisible();
      // The dialog fades and zooms in; the screenshot is of where it lands.
      await quick.evaluate((el) => Promise.all(el.getAnimations({ subtree: true }).map((a) => a.finished)));
      await page.mouse.move(1, 1);
      await page.screenshot({ path: process.env.PATH_QUICK_VIEW_SCREENSHOT || 'tests/results/bw-lolf-quick-view.png' });

      // And its Files button takes it to the Files tab.
      await quick.getByTestId('path-quick-view-files').click();
      await expect(quick).toBeHidden();
      await expect(page.getByTestId('files-viewer')).toHaveAttribute('data-file', outside);
      await expect(page.getByText('kept outside the project')).toBeVisible();
      await page.screenshot({ path: process.env.PATH_FILES_TAB_SCREENSHOT || 'tests/results/bw-lolf-outside-in-files.png' });

      // A file in the temp folder opens in the quick view as well.
      await page.goBack();
      await expect(page.getByText('Written outside the repo')).toBeVisible();
      await message.locator(`[data-path-mention="${temp}"]`).click();
      await expect(quick).toHaveAttribute('data-path', temp);
      await expect(quick.getByText('kept in the temp folder')).toBeVisible();
      await quick.evaluate((el) => Promise.all(el.getAnimations({ subtree: true }).map((a) => a.finished)));
      await page.screenshot({ path: process.env.PATH_TEMP_SCREENSHOT || 'tests/results/bw-vxhal-temp-quick-view.png' });
      await page.keyboard.press('Escape');
      await expect(quick).toBeHidden();

      // A project file named inside code opens straight in the Files tab.
      await expect(page.getByText('Written outside the repo')).toBeVisible();
      await message.locator(`code [data-path-mention="${renderer}"]`).first().click();
      await expect(page.getByTestId('files-viewer')).toHaveAttribute('data-file', renderer);
      await expect(page.getByTestId('path-quick-view')).toHaveCount(0);
    }
  } finally {
    if (project) await request.delete(`/api/projects/${project.id}`);
    discardFixture(run);
    rmSync(scratch, { recursive: true, force: true });
  }
});
