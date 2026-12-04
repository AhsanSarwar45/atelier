/**
 * How a message from another chat reaches a chat in a turn, on a real Claude
 * chat: no scripted agent, because what is proved is what the provider does
 * with a message steered into its turn.
 *
 * - By default (`atelier tool chat send`) the message goes in after the
 *   running tool call: that call finishes with its own output, and the chat
 *   answers the message before it goes on to its next step.
 * - With `--urgent` the turn is interrupted, as the user's Send now does: the
 *   running command is cut short and the chat answers at once.
 *
 *   scripts/workbench-e2e.sh tests/e2e/agent-messages-wait-for-the-tool-call.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-message-delivery');
const SHOTS = 'tests/results/message-delivery';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.skip(
  Boolean(process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters')),
  'needs the real Claude adapter, not the scripted one',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'message delivery fixture', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

async function chat(request: APIRequestContext): Promise<string> {
  const { id } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  })) as { id: string };
  return id;
}

/** `atelier tool chat ARGS` run as chat `as`; its output. */
function atelier(as: string, args: string[]): string {
  return execFileSync(ATELIER, ['tool', 'chat', ...args], {
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: as },
  });
}

/** What chat `id` said, one entry per assistant message, oldest first. */
function said(as: string, id: string): string[] {
  return atelier(as, ['read', id]).split(/\n\n(?=(?:User|Assistant): )/)
    .filter((part) => part.startsWith('Assistant: '));
}

/** Chat `id`'s state as `chat who` shows it to chat `as`. */
function state(as: string, id: string): string {
  const row = atelier(as, ['who', '--all']).split('\n').find((line) => line.startsWith(id));
  return row?.split(/\s+/)[1] ?? '';
}

test('a message from another chat goes in after the running tool call', async ({ page, request }) => {
  test.setTimeout(300_000);
  mkdirSync(SHOTS, { recursive: true });
  const sender = await chat(request);
  const busy = await chat(request);
  await command(request, {
    type: 'prompt.send', sessionId: busy,
    text: 'Use the Bash tool to run exactly `sleep 25; touch first.txt`. After it, run exactly `sleep 25; touch second.txt`. Then reply with the single word FINISHED. If a message from another chat arrives, do what it asks first.',
  });
  await expect.poll(() => state(sender, busy), { timeout: 90_000, intervals: [1_000] }).toBe('running_tool');
  const sent = atelier(sender, ['send', busy, '--text', 'Reply with the single word PINEAPPLE before you do anything else.']);
  expect(sent).toContain('after its current tool call');

  await expect.poll(() => said(sender, busy).some((line) => line.includes('PINEAPPLE')), { timeout: 180_000, intervals: [1_000] }).toBe(true);
  // The running call was not cut short: the file it makes when it ends is there.
  expect(existsSync(join(ROOT, 'first.txt')), 'the running command was cut short').toBe(true);
  // It was read before the turn ended: the answer comes before FINISHED.
  const lines = said(sender, busy);
  const answer = lines.findIndex((line) => line.includes('PINEAPPLE'));
  const finished = lines.findIndex((line) => line.includes('FINISHED'));
  expect(finished === -1 || answer < finished, lines.join('\n---\n')).toBe(true);

  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${busy}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await page.screenshot({ path: `${SHOTS}/after-tool-call.png`, fullPage: true });
  await command(request, { type: 'session.stop', sessionId: busy }).catch(() => undefined);
  await command(request, { type: 'session.stop', sessionId: sender }).catch(() => undefined);
});

test('an urgent message interrupts the running tool call', async ({ request }) => {
  test.setTimeout(300_000);
  const sender = await chat(request);
  const busy = await chat(request);
  await command(request, {
    type: 'prompt.send', sessionId: busy,
    text: 'Use the Bash tool to run exactly `sleep 150; touch long.txt`, then reply with the single word FINISHED.',
  });
  await expect.poll(() => state(sender, busy), { timeout: 90_000, intervals: [1_000] }).toBe('running_tool');
  const sentAt = Date.now();
  const sent = atelier(sender, ['send', busy, '--urgent', '--text', 'Reply with the single word MANGO.']);
  expect(sent).toContain('Interrupted.');
  await expect.poll(() => said(sender, busy).some((line) => line.includes('MANGO')), { timeout: 90_000, intervals: [1_000] }).toBe(true);
  expect(Date.now() - sentAt, 'the urgent message waited for the 150 s command').toBeLessThan(100_000);
  expect(existsSync(join(ROOT, 'long.txt')), 'the 150 s command ran to its end').toBe(false);
  await command(request, { type: 'session.stop', sessionId: busy }).catch(() => undefined);
  await command(request, { type: 'session.stop', sessionId: sender }).catch(() => undefined);
});
