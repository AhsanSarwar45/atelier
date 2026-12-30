import { gunzipSync } from 'node:zlib';

import { chromium, expect, test as base } from '@playwright/test';

import { aProjectOfItsOwn, command } from './fixture-external';

const test = base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
});

test('reopening a chat restores a turn missed by the sidebar without reloading', async ({ page, request }) => {
  expect(process.env.WORKBENCH_E2E_RUN).toBeTruthy();
  expect(process.env.BEADS_E2E_ACP_ADAPTERS).toMatch(/tests\/fixtures\/acp-adapters$/);
  const project = await aProjectOfItsOwn(request, 'transcript-resume');
  const sessions: string[] = [];
  const start = async (title: string) => {
    const response = await command(request, {
      type: 'session.start', provider: 'claude', projectId: project.id, projectPath: project.path, title,
    });
    expect(response.ok, response.body).toBe(true);
    const id = response.said.id!;
    sessions.push(id);
    return id;
  };
  const send = async (sessionId: string, text: string) => {
    const response = await command(request, { type: 'prompt.send', sessionId, text });
    expect(response.ok, response.body).toBe(true);
  };
  const select = async (id: string) => {
    await page.locator(`[data-testid="restore-row"][data-row-key="${id}"]`).getByTestId('row-name').click();
    await expect(page.getByTestId('chat-tab')).toHaveAttribute('data-session-id', id);
  };
  try {
    const chat = await start('Release checks');
    const other = await start('Other conversation');
    const first = 'Start the release checks and say you read this.';
    const missed = 'Review the test results and say you read this.';
    const last = 'Continue and say you read this.';
    await page.route(/\/api\/projects(\?.*)?$/, route => {
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      return route.continue({ url: url.toString() });
    });

    // Drop one background turn at the network boundary. All chat snapshots
    // and the following turn come from the real server unchanged.
    let turns = 0;
    let inTurn = false;
    await page.routeWebSocket(/\/api\/live/, socket => {
      let selected = new URL(socket.url()).searchParams.get('chat');
      const server = socket.connectToServer();
      socket.onMessage(raw => {
        if (typeof raw === 'string') selected = JSON.parse(raw).chat;
        server.send(raw);
      });
      server.onMessage(raw => {
        if (selected === other) {
          const frame = JSON.parse(typeof raw === 'string' ? raw : gunzipSync(raw).toString());
          const event = frame.tag === 'workbench' && JSON.parse(frame.data).event;
          if (event?.sessionId === chat) {
            const drop = turns === 0;
            if (event.type === 'message.started' && event.role === 'user') inTurn = true;
            if (inTurn && event.type === 'session.state' && event.state === 'idle') {
              turns++;
              inTurn = false;
            }
            if (drop) return;
          }
        }
        socket.send(raw);
      });
    });

    await send(chat, first);
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await expect(page.getByTestId('assistant-message').filter({ hasText: first })).toBeVisible();
    await select(other);
    await expect(page.getByTestId('chat-loading')).toHaveCount(0);
    await send(chat, missed);
    await expect.poll(() => turns).toBe(1);
    await send(chat, last);
    await expect.poll(() => turns).toBe(2);
    await select(chat);
    const messages = page.getByTestId('user-message');
    await expect(messages.filter({ hasText: last })).toBeVisible();
    try {
      await expect.poll(() => messages.evaluateAll(rows => rows.map(row => {
        const copy = row.cloneNode(true) as HTMLElement;
        copy.querySelectorAll('time').forEach(time => time.remove());
        return copy.textContent;
      }))).toEqual([first, missed, last]);
      await expect(page.getByTestId('assistant-message').filter({ hasText: missed })).toBeVisible();
    } finally {
      await page.screenshot({ path: test.info().outputPath('reopened-chat.png') });
    }
  } finally {
    try {
      for (const sessionId of sessions) await command(request, { type: 'session.stop', sessionId });
    } finally {
      await project.remove();
    }
  }
});
