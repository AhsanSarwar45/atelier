import { randomUUID } from 'node:crypto';
import { appendFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { discardFixture, makeFixtureProject } from './fixture-project';
import { writeChatSpokenAt } from './fixture-record';

/**
 * A chat that ran `atelier` commands reads as what each one did, not as the
 * shell line: the labels come from the program's own command list
 * (atelier-commands.generated.ts), so the newer areas — workflows, chats,
 * worktrees, settings — read as well as tasks always did.
 *
 * Proved off a written record, so the real app draws the real rows.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/atelier-commands-read-as-what-they-did.spec.ts
 */

const RUN = join(__dirname, '..', '.workbench-run-atelier-labels');
const PROJECT = join(RUN, 'project');
const OPEN_MS = 60_000;

/** Each command the chat ran, and what its row must say. */
const RAN: [string, string][] = [
  ['atelier workflow list', 'Listed workflows'],
  ['atelier workflow show review --json', 'Read workflow review'],
  ['atelier task show 12', 'Read task #12'],
  ['atelier chat rename chat-1 Login fix', 'Renamed chat chat-1'],
  ['atelier settings get search', 'Read the search settings'],
  ['atelier worktree delete ../repo-job', 'Deleted worktree ../repo-job'],
];

async function projectAt(request: APIRequestContext, name: string, path: string): Promise<{ id: string }> {
  const made = await request.post('/api/projects', { data: { name, path } });
  expect(made.status(), await made.text()).toBe(201);
  return (await made.json()) as { id: string };
}

/** The calls, each with its answer, written after the chat's own turns. */
function ranCommands(record: string, sessionId: string, cwd: string, lastUuid: string): void {
  const began = Date.now() - 10 * 60 * 1000;
  const when = (seconds: number): string => new Date(began + seconds * 1000).toISOString();
  const rows: Record<string, unknown>[] = [];
  let parent = lastUuid;
  RAN.forEach(([command], n) => {
    const call = `toolu_atelier_${n}`;
    const ask = `atelier-call-${n}`;
    const answer = `atelier-answer-${n}`;
    rows.push(
      {
        sessionId,
        cwd,
        timestamp: when(n * 4),
        parentUuid: parent,
        uuid: ask,
        type: 'assistant',
        message: {
          id: `msg_atelier_${n}`,
          model: 'claude-opus-5',
          role: 'assistant',
          content: [{ type: 'tool_use', id: call, name: 'Bash', input: { command } }],
        },
      },
      {
        sessionId,
        cwd,
        timestamp: when(n * 4 + 1),
        parentUuid: ask,
        uuid: answer,
        type: 'user',
        message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: call, content: 'ok' }] },
        toolUseResult: { stdout: 'ok', stderr: '', interrupted: false, isImage: false, noOutputExpected: false },
      },
    );
    parent = answer;
  });
  appendFileSync(record, rows.map((row) => JSON.stringify(row)).join('\n') + '\n');
}

test.setTimeout(120_000);

test('every atelier command the chat ran reads as what it did', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  discardFixture(RUN);
  mkdirSync(RUN, { recursive: true });
  makeFixtureProject(PROJECT, join(RUN, 'reports'));
  const project = await projectAt(request, 'workbench-atelier-labels', PROJECT);
  const sessionId = randomUUID();
  const chat = writeChatSpokenAt({ cwd: PROJECT, sessionId, at: new Date(Date.now() - 20 * 60 * 1000), name: 'Atelier commands' });
  ranCommands(chat.path, sessionId, PROJECT, `dated-${sessionId}-u2`);

  try {
    await page.goto(`/project?id=${project.id}&tab=chat`);
    const row = page.locator(`[data-testid="restore-row"][data-external-id="${sessionId}"]`);
    await row.waitFor({ timeout: OPEN_MS });
    await row.getByTestId('row-name').click();
    await page.getByTestId('chat-tab').waitFor({ timeout: OPEN_MS });

    const transcript = page.getByTestId('transcript');
    const calls = transcript.locator('[data-testid="tool-row"][data-tool-name="Bash"]');
    await expect(calls).toHaveCount(RAN.length, { timeout: OPEN_MS });
    for (const [command, said] of RAN) {
      await expect(transcript.getByText(said, { exact: true }), `${command} does not read "${said}"`).toBeVisible();
    }
    // A delete is marked as one: the worktree row is the only grave one.
    const grave = calls.filter({ hasText: 'Deleted worktree' });
    await expect(grave).toHaveCount(1);

    await page.waitForTimeout(400);
    await transcript.screenshot({ path: 'tests/results/atelier-command-labels.png', animations: 'disabled' });
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    chat.remove();
    discardFixture(RUN);
  }
});
