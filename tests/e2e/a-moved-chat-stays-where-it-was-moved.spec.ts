import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

/**
 * A chat moved to another worktree is shown there on every load.
 *
 * Claude's record of the conversation still names the worktree it began in.
 * The chat list and the chat's own facts read that record whenever it was in
 * hand and the saved chat otherwise, so the chat flipped between the two
 * worktrees from one reload to the next.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/a-moved-chat-stays-where-it-was-moved.spec.ts
 */

const RUN = process.env.WORKBENCH_E2E_RUN ?? join(__dirname, '..', '.e2e-run-moved-chat');
const SHOTS = join(RUN, 'shots');
const WAIT = 60_000;

test.use({ viewport: { width: 1400, height: 900 } });

function git(at: string, ...args: string[]): string {
  return execFileSync('git', args, { cwd: at, stdio: 'pipe' }).toString();
}

async function command(request: APIRequestContext, data: Record<string, unknown>): Promise<unknown> {
  const response = await request.post('/api/workbench/command', { data });
  const text = await response.text();
  expect(response.status(), text).toBe(200);
  return JSON.parse(text);
}

test('a chat moved to another worktree is shown there on every reload', async ({ page, request }) => {
  test.setTimeout(240_000);
  const claude = process.env.CLAUDE_CONFIG_DIR;
  expect(claude, 'run through scripts/workbench-e2e.sh').toBeTruthy();
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));

  const base = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-moved-chat-')));
  const main = join(base, 'main');
  const first = join(main, 'worktrees', 'first-room');
  const second = join(main, 'worktrees', 'second-room');
  mkdirSync(main);
  git(main, 'init', '-q', '-b', 'main', '.');
  git(main, 'config', 'user.name', 'Atelier Tester');
  git(main, 'config', 'user.email', 'tester@atelier.test');
  git(main, 'config', 'commit.gpgsign', 'false');
  mkdirSync(join(main, '.atelier'));
  writeFileSync(
    join(main, '.atelier', 'project.toml'),
    'schema_version = 1\n\n[project]\ndisplay_name = "moved-chat"\nsummary = ""\n',
  );
  writeFileSync(join(main, 'README.md'), 'hello\n');
  git(main, 'add', '.');
  git(main, 'commit', '-qm', 'seed');
  git(main, 'worktree', 'add', '-q', '-b', 'first-room', first);
  git(main, 'worktree', 'add', '-q', '-b', 'second-room', second);

  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const made = await request.post('/api/projects', { data: { name: 'moved-chat', path: main, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string; path: string };
  const sessionId = 'moved-chat';
  const externalId = '0f6a2d4e-5b1c-4e8a-9d3f-7a2b6c1e9f40';
  const recordIn = (cwd: string) => join(claude!, 'projects', cwd.replace(/[^a-zA-Z0-9]/g, '-'));

  try {
    mkdirSync(SHOTS, { recursive: true });
    // Claude's record of a conversation begun in the first worktree.
    mkdirSync(recordIn(first), { recursive: true });
    writeFileSync(
      join(recordIn(first), `${externalId}.jsonl`),
      `${JSON.stringify({
        type: 'user', timestamp: new Date().toISOString(), cwd: first, sessionId: externalId,
        message: { role: 'user', content: 'Where am I working?' },
      })}\n`,
    );
    await command(request, {
      type: 'session.open',
      sessionId,
      externalId,
      provider: 'claude',
      projectId: project.id,
      projectPath: project.path,
      cwd: first,
      title: 'Moved chat',
      lastActiveAt: new Date().toISOString(),
    });
    await command(request, { type: 'session.move', sessionId, cwd: second });

    for (let load = 1; load <= 4; load += 1) {
      await page.goto(`/project?id=${project.id}&tab=chat`);
      const row = page.locator(`[data-testid="restore-row"][data-row-key="${sessionId}"]`);
      // The full list, with Claude's records read, has replaced the quick one.
      await expect(row).toHaveAttribute('data-folder', 'second-room', { timeout: WAIT });
      await row.getByTestId('row-name').click();
      await expect(page.getByTestId('chat-tab')).toHaveAttribute('data-session-id', sessionId, { timeout: WAIT });
      await expect(page.getByTestId('chat-folder-chip')).toHaveText('second-room', { timeout: WAIT });
      await expect(page.getByTestId('chat-branch-chip')).toHaveText('second-room');
      await expect(page.getByTestId('worktree-missing')).toHaveCount(0);
      const facts = await (await request.get(`/api/workbench/session/${sessionId}`)).json() as { cwd: string; folderMissing: boolean };
      expect(facts.cwd, `load ${load}`).toBe(second);
      expect(facts.folderMissing, `load ${load}`).toBe(false);
      await expect(row).toHaveAttribute('data-folder', 'second-room');
    }
    await page.getByTestId('chat-status-line').screenshot({ path: join(SHOTS, 'moved-chat.png') });
    expect(errors, 'page errors').toEqual([]);
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    rmSync(base, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
  }
});
