import { gunzipSync } from 'node:zlib';

import { chromium, expect, test as base, type APIRequestContext } from '@playwright/test';

import { aProjectOfItsOwn, command } from './fixture-external';

const test = base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
});

function sessionStarter(request: APIRequestContext, project: { id: string; path: string }, sessions: string[]) {
  return async (title: string) => {
    const response = await command(request, {
      type: 'session.start', provider: 'claude', projectId: project.id, projectPath: project.path, title,
    });
    expect(response.ok, response.body).toBe(true);
    const id = response.said.id!;
    sessions.push(id);
    return id;
  };
}

test('reopening a chat restores a turn missed by the sidebar without reloading', async ({ page, request }) => {
  expect(process.env.WORKBENCH_E2E_RUN).toBeTruthy();
  expect(process.env.BEADS_E2E_ACP_ADAPTERS).toMatch(/tests\/fixtures\/acp-adapters$/);
  const project = await aProjectOfItsOwn(request, 'transcript-resume');
  const sessions: string[] = [];
  const start = sessionStarter(request, project, sessions);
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

for (const width of [1376, 390]) {
  test('a fast reply never reverses the scroll during send at ' + width + 'px', async ({ page, request }) => {
    expect(process.env.WORKBENCH_E2E_RUN).toBeTruthy();
    expect(process.env.BEADS_E2E_ACP_ADAPTERS).toMatch(/tests\/fixtures\/acp-adapters$/);
    await page.setViewportSize({ width, height: 900 });
    const project = await aProjectOfItsOwn(request, 'send-motion');
    const sessions: string[] = [];
    try {
      const chat = await sessionStarter(request, project, sessions)('Conversation history');
      const first = 'Review the notes. '.repeat(32) + 'Please say you read this.';
      const response = await command(request, { type: 'prompt.send', sessionId: chat, text: first });
      expect(response.ok, response.body).toBe(true);
      await page.route(/\/api\/projects(\?.*)?$/, route => {
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        return route.continue({ url: url.toString() });
      });
      await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
      const pane = page.getByTestId('transcript');
      const last = pane.getByTestId('assistant-message').last();
      const editor = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(last).toContainText('Review the notes.');
      const skip = page.getByRole('button', { name: 'Skip this version' });
      await page.addLocatorHandler(skip, () => skip.click());
      const submit = () => width < 768
        ? page.getByRole('button', { name: /^Send\b/ }).first().click()
        : editor.press('Enter');
      // Fill the viewport with completed turns. Start each measurement after
      // both the last reply and the change in composer height have settled.
      for (let i = 1; i <= 4; i++) {
        const prompt = 'Check section ' + i + ' of the conversation history and say you read this.';
        await editor.fill(prompt);
        await submit();
        await expect(last).toContainText(prompt);
      }
      for (const prompt of [
        'Check again and say you read this.',
        'Review the transcript for layout changes. '.repeat(3) + 'Please say you read this.',
        'I am talking about stuttering and flickering when switching or opening past chats and when sending messages and a lot of interactions. Please say you read this.',
      ]) {
        const composer = page.getByTestId('composer-frame');
        await composer.evaluate(el => {
          const positions: number[] = [];
          let raf = 0;
          const sample = () => {
            positions.push(el.getBoundingClientRect().top);
            raf = requestAnimationFrame(sample);
          };
          sample();
          Object.assign(window, { stopComposerTrace: () => { cancelAnimationFrame(raf); return positions; } });
        });
        await editor.click();
        await page.keyboard.insertText(prompt);
        await page.waitForTimeout(400);
        const positions = await page.evaluate(() => (window as typeof window & { stopComposerTrace(): number[] }).stopComposerTrace());
        expect(await composer.locator('.cm-scroller').evaluate(el => el.offsetHeight - el.clientHeight),
          'wrapped text added a horizontal scrollbar').toBe(0);
        if (prompt.includes('transcript')) {
          const start = positions[0]!;
          const end = positions.at(-1)!;
          expect(end).toBeLessThan(start);
          expect.soft(positions.some(y => y < start - 1 && y > end + 1), 'composer grew in a single frame').toBe(true);
        }
        await last.evaluate(el => {
          const anchor = el.closest<HTMLElement>('[data-transcript-key]')!;
          const pane = anchor.closest<HTMLElement>('[data-transcript]')!;
          if (pane.scrollHeight <= pane.clientHeight) throw new Error('Conversation must fill the viewport');
          const frames: { time: number; top: number | null; gap: number; working: boolean; overflow: number }[] = [];
          let raf = 0;
          function sample() {
            frames.push({
              time: performance.now(), top: anchor.isConnected ? anchor.getBoundingClientRect().top : null,
              composer: document.querySelector('[data-testid="composer-frame"]')!.getBoundingClientRect().top,
              gap: pane.scrollHeight - pane.clientHeight - pane.scrollTop,
              working: !!pane.querySelector('[data-testid="working-line"]'),
              overflow: document.documentElement.scrollWidth - innerWidth,
            });
            raf = requestAnimationFrame(sample);
          }
          sample();
          Object.assign(window, { stopSendTrace: () => { cancelAnimationFrame(raf); return frames; } });
        });
        await submit();
        await expect(last).toContainText(prompt);
        await page.waitForTimeout(500);
        const frames = await page.evaluate(() => (window as typeof window & {
          stopSendTrace(): { top: number | null; gap: number; overflow: number; composer: number }[];
        }).stopSendTrace());
        await test.info().attach('send-frames', { body: JSON.stringify(frames), contentType: 'application/json' });
        expect(frames.length).toBeGreaterThan(5);
        expect(frames.every(frame => frame.top !== null && frame.overflow <= 0)).toBe(true);
        expect(frames.at(-1)!.gap).toBeLessThanOrEqual(1);
        const top = frames.map(frame => frame.top!);
        expect(top.at(-1)!).toBeLessThan(top[0]!);
        const reversal = Math.max(...top.map((y, i) => y - Math.min(...top.slice(0, i + 1))));
        expect.soft(reversal, 'previous message moved down during send').toBeLessThanOrEqual(1);
        const from = frames[0]!.composer;
        const to = frames.at(-1)!.composer;
        if (to > from + 1) {
          expect.soft(frames.some(f => f.composer > from + 1 && f.composer < to - 1), 'composer collapsed in a single frame').toBe(true);
        }
      }
    } finally {
      try {
        for (const sessionId of sessions) await command(request, { type: 'session.stop', sessionId });
      } finally {
        await project.remove();
      }
    }
  });
}
