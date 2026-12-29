/**
 * A chat has one agent, from the moment it starts until it ends (task 120).
 *
 * An agent takes seconds to start. A page closed in that time used to leave
 * the agent running with no record of it, and a second message used to start
 * another one. The provider then refused every later message with "already has
 * an active writer", and the chat stayed unusable until the process was ended
 * by hand.
 *
 * The scripted agent here takes seconds to open a conversation and, like
 * Codex, is its only writer for as long as it runs:
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   BEADS_E2E_ACP_START_MS=4000 \
 *     scripts/workbench-e2e.sh tests/e2e/a-chat-has-one-agent-while-it-starts.spec.ts
 */
import { randomUUID } from 'node:crypto';
import { mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { command, processesOf } from './fixture-external';

const START_MS = Number(process.env.BEADS_E2E_ACP_START_MS ?? 0);
const ROOT = join(process.env.WORKBENCH_E2E_RUN ?? join(__dirname, '..', '.e2e-run'), `one-agent-${process.env.TEST_PARALLEL_INDEX ?? 0}`);
const SHOTS = 'tests/results/a-chat-has-one-agent-while-it-starts';
const FIRST = 'First message: say you read this.';
const SECOND = 'Second message: say you read this.';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || START_MS < 3_000,
  'needs the scripted ACP agent slow to start; see the comment above',
);

test.describe.configure({ timeout: 120_000 });

let project: { id: string; path: string } | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  mkdirSync(SHOTS, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'one agent fixture', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as { id: string; path: string };
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test.beforeEach(async ({ page }) => {
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

/** The chat's agents: every process of the chat that runs the scripted adapter. */
function agentsOf(chat: string): number[] {
  return processesOf(chat).filter((pid) => {
    try {
      return readFileSync(`/proc/${pid}/cmdline`, 'utf8').includes('claude-acp');
    } catch {
      return false;
    }
  });
}

/**
 * The chat's agent, while it starts. Opening a saved chat first reads its
 * history with an agent of its own, and the chat's agent waits for that one.
 */
async function theStartingAgent(chat: string): Promise<number> {
  await expect.poll(() => agentsOf(chat).length, { timeout: START_MS + 10_000, intervals: [100] }).toBe(1);
  return agentsOf(chat)[0]!;
}

/** A saved chat with no agent, open on screen. */
async function aSavedChat(page: Page, request: APIRequestContext, provider: string): Promise<string> {
  const started = await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider,
    permissionMode: 'bypassPermissions', title: `One agent ${randomUUID().slice(0, 8)}`,
  });
  expect(started.ok, started.body).toBe(true);
  const chat = started.said.id!;
  const stopped = await command(request, { type: 'session.stop', sessionId: chat });
  expect(stopped.ok, stopped.body).toBe(true);
  await expect.poll(() => agentsOf(chat), { timeout: 20_000 }).toEqual([]);
  await open(page, chat);
  return chat;
}

async function open(page: Page, chat: string) {
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('composer').waitFor({ timeout: 60_000 });
}

async function send(page: Page, text: string) {
  await page.getByTestId('composer').fill(text);
  await page.getByTestId('composer').press('ControlOrMeta+Enter');
}

/** The agent that answered this message. It is answered once, by one agent. */
async function readBy(page: Page, text: string): Promise<number> {
  const answer = page.getByTestId('assistant-message').filter({ hasText: /Agent \d+ read:/ }).filter({ hasText: text });
  await expect(answer).toHaveCount(1, { timeout: START_MS * 3 + 20_000 });
  return Number(/Agent (\d+) read:/.exec((await answer.textContent()) ?? '')![1]);
}

for (const provider of ['claude', 'codex']) {
  test(`${provider}: a page reloaded while the agent starts loses no message`, async ({ page, request }) => {
    const chat = await aSavedChat(page, request, provider);
    await send(page, FIRST);
    const starting = await theStartingAgent(chat);

    await page.reload();
    await page.getByTestId('composer').waitFor({ timeout: 60_000 });
    await send(page, SECOND);

    expect(await readBy(page, SECOND)).toBe(starting);
    expect(await readBy(page, FIRST)).toBe(starting);
    expect(agentsOf(chat)).toEqual([starting]);
    await expect(page.getByText('active writer')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/${provider}-after-reload.png` });
  });

  test(`${provider}: a second message sent while the agent starts goes to that agent`, async ({ page, request }) => {
    const chat = await aSavedChat(page, request, provider);
    await send(page, FIRST);
    const starting = await theStartingAgent(chat);
    // Another program's message, such as a workflow stage's prompt.
    const second = await command(request, { type: 'prompt.send', sessionId: chat, text: SECOND });
    expect(second.ok, second.body).toBe(true);

    expect(await readBy(page, FIRST)).toBe(starting);
    expect(await readBy(page, SECOND)).toBe(starting);
    expect(agentsOf(chat)).toEqual([starting]);
    await page.screenshot({ path: `${SHOTS}/${provider}-second-message.png` });
  });

  test(`${provider}: a chat stopped while its agent starts leaves no agent, and takes the next message`, async ({ page, request }) => {
    const chat = await aSavedChat(page, request, provider);
    await send(page, FIRST);
    await theStartingAgent(chat);
    const stopped = await command(request, { type: 'session.stop', sessionId: chat });
    expect(stopped.ok, stopped.body).toBe(true);
    await expect.poll(() => agentsOf(chat), { timeout: 10_000 }).toEqual([]);

    await open(page, chat);
    await send(page, SECOND);
    await readBy(page, SECOND);
    expect(agentsOf(chat)).toHaveLength(1);
    await expect(page.getByText('active writer')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/${provider}-after-stop.png` });
  });

  test(`${provider}: a chat stopped while its history is read takes the next message`, async ({ page, request }) => {
    const chat = await aSavedChat(page, request, provider);
    const sent = page.waitForRequest((asked) => asked.method() === 'POST' && !!asked.postData()?.includes(FIRST));
    await send(page, FIRST);
    await sent;
    // The chat's own agent has not started: its history is still being read.
    await page.waitForTimeout(500);
    expect(agentsOf(chat)).toEqual([]);
    const stopped = await command(request, { type: 'session.stop', sessionId: chat });
    expect(stopped.ok, stopped.body).toBe(true);

    await send(page, SECOND);
    await readBy(page, SECOND);
    expect(agentsOf(chat)).toHaveLength(1);
    await expect(page.getByText('active writer')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/${provider}-stopped-while-read.png` });
  });
}
