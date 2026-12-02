import { join } from 'node:path';

import { expect, test } from '@playwright/test';


import { discardFixture, makeFixtureProject } from './fixture-project';
import { foldAll } from '../../src/workbench/fold';

import type { WbpEvent } from '../../src/workbench/protocol';

/**
 * A sent message wears its attachment's chip in place (bw-oamr.2, bw-oamr.4).
 *
 * The message input shows an attachment as a small badge chip sitting in the
 * sentence. Sending used to throw that chip away and leave the app's own
 * `[Image: name]` prose in its place, so what they read back was not what they
 * wrote.
 *
 * The place travels as a number on the image now, so the sent message wears
 * the same chip in the same spot, and the images keep the grid above the
 * words they always had.
 *
 * Set BADGE_IN_PLACE_BEFORE to seed the same message the old way — the prose in
 * the text, no position on either image — which is how the "before" half of
 * the evidence is taken.
 */

const CHAT = 'badge-in-place-fixture';

// A 160x100 checkerboard. Big enough to be seen in the evidence: an image
// too small to make out proves the count and nothing a reader can check.
const IMAGE =
  'data:image/png;base64,' +
  'iVBORw0KGgoAAAANSUhEUgAAAKAAAABkCAAAAAAk3WRTAAAAbklEQVR42u3ZMQ0AMAwDsMIp' +
  'fyhDNAK5u6ly7hx+o9QJ6ZBXvQIEBAQEBAQEBAQEXA38CZN6gICAgICAgICAgIC7gVYdICAg' +
  'ICAgICAgIKCfxOwEBAQEBAQEBAQE9JNYdYCAgICAgICAgICA470LgSCGQy0Mr04AAAAASUVO' +
  'RK5CYII=';

test('a sent message wears its attachment chip where the badge sat', async ({ page, request }) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  const run = join(process.cwd(), 'tests', '.workbench-run-badge-in-place');
  const projectPath = makeFixtureProject(join(run, 'project'), join(run, 'reporting'));

  const before = process.env.BADGE_IN_PLACE_BEFORE;
  // How the composer used to write it: its own prose where each badge stood,
  // and nothing anywhere saying where the images belonged.
  const oldText = 'Here is the board [Image: board.png] and here is the chat [Image: chat.png] beside it';
  // And how it writes it now: the user's words only, with the place on the image.
  const newText = 'Here is the board  and here is the chat  beside it';
  const text = before ? oldText : newText;
  const board = { mime: 'image/png', dataUrl: IMAGE, alt: 'board.png', ...(before ? {} : { at: newText.indexOf(' and here') + 1 }) };
  const chat = { mime: 'image/png', dataUrl: IMAGE, alt: 'chat.png', ...(before ? {} : { at: newText.indexOf(' beside it') + 1 }) };

  const base = { sessionId: CHAT, at: new Date(0).toISOString() };
  const events: WbpEvent[] = [
    { ...base, seq: 1, type: 'session.started', provider: 'claude', externalId: 'fixture', model: 'opus', cwd: projectPath, permissionMode: 'on-request' },
    { ...base, seq: 2, type: 'message.started', messageId: 'sent', role: 'user', composedHere: true },
    { ...base, seq: 3, type: 'image', messageId: 'sent', image: board },
    { ...base, seq: 4, type: 'image', messageId: 'sent', image: chat },
    { ...base, seq: 5, type: 'text.delta', messageId: 'sent', text },
    { ...base, seq: 6, type: 'message.completed', messageId: 'sent' },
    { ...base, seq: 7, type: 'session.state', state: 'idle', label: 'Ready' },
  ] as WbpEvent[];
  const snapshot = foldAll(events);

  await page.addInitScript(({ chat: name, view }) => {
    class FixtureSocket {
      static OPEN = 1;
      static CLOSED = 3;
      readyState = FixtureSocket.OPEN;
      onmessage: ((event: MessageEvent) => void) | null = null;
      constructor(url: string) {
        if (new URL(url).searchParams.get('chat') === name) setTimeout(() => this.onmessage?.(new MessageEvent('message', {
          data: JSON.stringify({ tag: 'chat.snapshot', scope: name, data: JSON.stringify(view) }),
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
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [{ sessionId: CHAT, externalId: 'fixture', provider: 'claude', title: 'A badge in place', state: 'idle', lastActiveAt: new Date(0).toISOString(), cwdHint: projectPath, runningElsewhere: false, externalSession: null }] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({ json: { sessionId: CHAT, origin: 'terminal', provider: 'claude', externalId: 'fixture', runningElsewhere: false, externalSession: null, title: 'A badge in place', cwd: projectPath } }));

  let project: { id: string } | null = null;
  try {
    const made = await request.post('/api/projects', { data: { name: 'Badge in place fixture', path: projectPath, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    project = await made.json();
    await page.goto(`/project?id=${project!.id}&tab=chat`);
    await page.getByTestId('restore-row').filter({ hasText: 'A badge in place' }).getByTestId('row-name').click();
    await expect(page.getByText('Here is the board')).toBeVisible();

    const message = page.locator('[data-testid="user-message"]');
    // The images keep their grid above the words, whichever way it was sent.
    await expect(message.locator('[data-testid="attachment-grid"]')).toHaveCount(1);
    await expect(message.locator('[data-testid="message-image"]')).toHaveCount(2);

    const chips = message.locator('[data-testid="message-attachment-badge"]');
    if (before) {
      // No chip at all, and the app's prose left standing in their sentence.
      await expect(chips).toHaveCount(0);
      await expect(message).toContainText('[Image: board.png]');
    } else {
      // The same chip the message input gives it, named and in order, with not a
      // bracket anywhere in what they wrote.
      await expect(chips).toHaveCount(2);
      await expect(chips.nth(0)).toHaveText('board.png');
      await expect(chips.nth(1)).toHaveText('chat.png');
      await expect(message).not.toContainText('[Image:');

      // Proven by position, not just by order: each chip sits on the same line
      // as the words it was attached between, which is what the message input
      // shows and what breaking the prose into blocks either side would lose.
      const words = await message.locator('p').first().boundingBox();
      const first = await chips.nth(0).boundingBox();
      const second = await chips.nth(1).boundingBox();
      expect(first!.y, 'the first chip is not on the line of the words it sat in')
        .toBeGreaterThanOrEqual(words!.y - 2);
      expect(first!.y + first!.height, 'the first chip is not on the line of the words it sat in')
        .toBeLessThanOrEqual(words!.y + words!.height + 2);
      expect(first!.x, 'the chips are not in the order they were attached').toBeLessThan(second!.x);
    }

    await page.screenshot({
      path: process.env.BADGE_IN_PLACE_SCREENSHOT || 'tests/results/bw-oamr-2-after.png',
      fullPage: false,
    });
  } finally {
    if (project) await request.delete(`/api/projects/${project.id}`);
    discardFixture(run);
  }
});
