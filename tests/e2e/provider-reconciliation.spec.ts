import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { restartInstance } from './restart';

import type { Provider, WbpEvent } from '../../src/workbench/protocol';

type Project = { id: string; path: string };

const RUN = process.env.WORKBENCH_E2E_RUN!;
const DATABASE = join(process.env.ATELIER_DATA_DIR!, 'workbench.db');
const BINARY = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

function sql(value: string): string {
  return `'${value.replaceAll("'", "''")}'`;
}

function execution(provider: Provider, operationId: string | null, parentOperationId: string | null = null) {
  return {
    conversationId: `${provider}-thread`,
    actorId: operationId === null ? `${provider}-root` : `${provider}-subagent`,
    actorName: operationId === null ? provider : `${provider} reviewer`,
    parentActorId: operationId === null ? null : `${provider}-root`,
    operationId,
    parentOperationId,
  };
}

function providerEvent(provider: Provider, eventId: string) {
  return { provider: provider, threadId: `${provider}-thread`, eventId, delivery: 'live' as const };
}

function event(provider: Provider, sessionId: string, seq: number, body: object): WbpEvent {
  return {
    ...body,
    seq,
    sessionId,
    at: new Date(Date.UTC(2026, 7, 28, 8, 0, seq)).toISOString(),
    providerEvent: providerEvent(provider, `native-${seq}`),
  } as WbpEvent;
}

function providerTimeline(provider: Provider, sessionId: string): WbpEvent[] {
  const subagent = `${provider}-subagent`;
  const spawn = `${provider}-spawn`;
  const root = execution(provider, null);
  const child = execution(provider, spawn, spawn);
  const command = provider === 'claude' ? 'Agent' : 'spawn_agent';
  const events = [
    event(provider, sessionId, 1, {
      type: 'session.started', provider, externalId: `${provider}-thread`, model: `${provider}-model`,
      cwd: RUN, permissionMode: 'never', execution: root,
    }),
    event(provider, sessionId, 2, { type: 'session.state', state: 'dormant', label: 'Asleep', execution: root }),
    event(provider, sessionId, 3, { type: 'message.started', messageId: `${provider}-user`, role: 'user', execution: root }),
    event(provider, sessionId, 4, { type: 'text.delta', messageId: `${provider}-user`, text: `Start the ${provider} reviewer.`, execution: root }),
    event(provider, sessionId, 5, { type: 'message.completed', messageId: `${provider}-user`, execution: root }),
    event(provider, sessionId, 6, {
      type: 'tool.started', toolCallId: spawn, name: command,
      input: { prompt: `Inspect the ${provider} session` }, title: `Started ${provider} reviewer`,
      parentToolCallId: null, execution: { ...root, operationId: spawn },
    }),
    event(provider, sessionId, 7, {
      type: 'agent.started', agentId: subagent, toolCallId: spawn, kind: 'subagent',
      what: `Inspect the ${provider} session`, agentType: 'reviewer', model: `${provider}-model`, execution: child,
    }),
    event(provider, sessionId, 8, {
      type: 'message.started', messageId: `${provider}-child-answer`, role: 'assistant',
      parentToolCallId: spawn, execution: child,
    }),
    event(provider, sessionId, 9, {
      type: 'text.delta', messageId: `${provider}-child-answer`, text: `${provider.toUpperCase()} CHILD DONE`, execution: child,
    }),
    event(provider, sessionId, 10, { type: 'message.completed', messageId: `${provider}-child-answer`, execution: child }),
    event(provider, sessionId, 11, {
      type: 'agent.finished', agentId: subagent, state: 'done', seconds: 4, tokens: 21, calls: 0,
      model: `${provider}-model`, result: `${provider.toUpperCase()} CHILD DONE`, execution: child,
    }),
    event(provider, sessionId, 12, {
      type: 'tool.completed', toolCallId: spawn, ok: true, output: `${provider.toUpperCase()} CHILD DONE`,
      title: `${provider} reviewer finished`, execution: { ...root, operationId: spawn },
    }),
  ];
  if (provider === 'codex') {
    events.push(
      event(provider, sessionId, 13, {
        type: 'tool.started', toolCallId: 'codex-wait', name: 'wait_agent', input: { ids: [subagent] },
        title: 'Waited for codex reviewer', parentToolCallId: null,
        execution: { ...root, operationId: 'codex-wait' },
      }),
      event(provider, sessionId, 14, {
        type: 'tool.completed', toolCallId: 'codex-wait', ok: true, output: `${subagent}: done`,
        title: 'Waited for codex reviewer to finish', execution: { ...root, operationId: 'codex-wait' },
      }),
    );
  }
  let next = events.length + 1;
  events.push(
    event(provider, sessionId, next++, {
      type: 'message.started', messageId: `${provider}-answer`, role: 'assistant', execution: root,
    }),
    event(provider, sessionId, next++, {
      type: 'text.delta', messageId: `${provider}-answer`, text: `${provider.toUpperCase()} PARENT DONE`, execution: root,
    }),
    event(provider, sessionId, next, {
      type: 'message.completed', messageId: `${provider}-answer`, execution: root,
    }),
  );
  return events;
}

function seedSession(project: Project, provider: Provider): string {
  const sessionId = `${provider}-canonical-session`;
  const now = '2026-08-28T08:00:00.000Z';
  const events = providerTimeline(provider, sessionId);
  const statements = [
    `INSERT INTO session
      (id, provider, external_id, project_id, project_path, cwd, model, permission_mode, title, state, origin, created_at, last_active_at)
      VALUES (${sql(sessionId)}, ${sql(provider)}, ${sql(`${provider}-thread`)}, ${sql(project.id)}, ${sql(project.path)},
        ${sql(project.path)}, ${sql(`${provider}-model`)}, 'never', ${sql(`${provider} native reconciliation`)},
        'dormant', 'app', ${sql(now)}, ${sql(now)});`,
    ...events.map((row) => `INSERT INTO event
      (session_id, seq, at, type, json, provider, provider_thread_id, provider_event_id)
      VALUES (${sql(sessionId)}, ${row.seq}, ${sql(row.at)}, ${sql(row.type)}, ${sql(JSON.stringify(row))},
        ${sql(provider)}, ${sql(`${provider}-thread`)}, ${sql(row.providerEvent!.eventId)});`),
  ];
  execFileSync('sqlite3', [DATABASE, `BEGIN IMMEDIATE;\n${statements.join('\n')}\nCOMMIT;`]);
  return sessionId;
}

async function createProject(request: APIRequestContext): Promise<Project> {
  const path = join(RUN, 'provider-reconciliation-project');
  mkdirSync(path, { recursive: true });
  const response = await request.post('/api/projects', {
    data: { name: 'provider reconciliation', path, isTest: true },
  });
  expect(response.status(), await response.text()).toBe(201);
  return (await response.json()) as Project;
}

async function restart(): Promise<void> {
  await restartInstance({
    binary: BINARY,
    serverPort: Number(process.env.BEADS_WEB_PORT),
    sidecarPort: Number(process.env.BEADS_WORKBENCH_PORT),
    env: process.env,
    healthUrl: `${process.env.BEADS_E2E_URL}/api/workbench/health`,
    logFile: join(RUN, 'server.log'),
  });
}

async function assertCanonical(page: Page, project: Project, provider: Provider, sessionId: string): Promise<void> {
  await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });

  await expect(page.getByTestId('user-message').filter({ hasText: `Start the ${provider} reviewer.` })).toHaveCount(1);
  const parent = page.getByTestId('assistant-message').filter({ hasText: `${provider.toUpperCase()} PARENT DONE` });
  await expect(parent).toHaveCount(1);
  await expect(parent).toHaveAttribute('data-actor-id', `${provider}-root`);
  await expect(parent).toHaveAttribute('data-conversation-id', `${provider}-thread`);

  // The subagent's native answer belongs to its child conversation, never to the
  // parent transcript as an ordinary root-agent message.
  await expect(page.getByTestId('assistant-message').filter({ hasText: `${provider.toUpperCase()} CHILD DONE` }))
    .toHaveCount(0);

  const command = provider === 'claude' ? 'Agent' : 'spawn_agent';
  const spawn = page.locator(`[data-testid="tool-row"][data-tool-name="${command}"]`);
  await expect(spawn).toHaveCount(1);
  await expect(spawn).toHaveAttribute('data-ran-kind', 'agent');
  await expect(spawn.getByTestId('tool-mark')).toBeVisible();
  await expect(spawn).toContainText(`${provider} reviewer finished`);

  const subagent = page.locator(`[data-testid="subagent-row"][data-agent="${provider}-subagent"]`);
  await expect(subagent).toHaveCount(1);
  await expect(subagent).toHaveAttribute('data-state', 'done');
  await expect(subagent.getByTestId('subagent-what')).toHaveText(`Inspect the ${provider} session`);
  if (!(await subagent.isVisible())) await page.getByTestId('toggle-stopped-agents').click();
  await subagent.click();
  const child = page.getByTestId('agent-view').getByTestId('assistant-message')
    .filter({ hasText: `${provider.toUpperCase()} CHILD DONE` });
  await expect(child).toHaveCount(1);
  await expect(child).toHaveAttribute('data-actor-id', `${provider}-subagent`);
  await expect(child).toHaveAttribute('data-parent-agent-id', `${provider}-root`);
  await page.getByTestId('agent-view-close').click();

  if (provider === 'codex') {
    const waited = page.locator('[data-testid="tool-row"][data-tool-name="wait_agent"]');
    await expect(waited).toHaveCount(1);
    await expect(waited).toContainText('Waited for codex reviewer to finish');
  }
}

test('Claude and Codex keep one recursive native timeline through repeated app restarts', async ({ page, request }) => {
  test.setTimeout(180_000);
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const project = await createProject(request);
  try {
    const sessions = {
      claude: seedSession(project, 'claude'),
      codex: seedSession(project, 'codex'),
    };

    for (let generation = 0; generation < 2; generation += 1) {
      await restart();
      await assertCanonical(page, project, 'claude', sessions.claude);
      await assertCanonical(page, project, 'codex', sessions.codex);
    }
  } finally {
    await request.delete(`/api/projects/${project.id}`).catch(() => {});
  }
});
