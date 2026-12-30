/**
 * An image of the conversation is put in the message and drawn on.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/marking-an-image.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { quadrantPng } from './fixture-png';
import { foldAll } from '../../src/workbench/fold';

import type { WbpEvent } from '../../src/workbench/protocol';

const CHAT = 'marking-an-image';
const RUN = join(__dirname, '..', '.workbench-run-marking-an-image');
const SHOT = (name: string) => join(__dirname, '..', 'results', `marking-${name}.png`);
/** The image is a square: red, blue, green and yellow quarters. */
const SIDE = 400;

test.afterAll(() => rmSync(RUN, { recursive: true, force: true }));

/** Opens a chat whose only message is one image from the user. */
async function openChat(page: Page, request: APIRequestContext): Promise<() => Promise<unknown>> {
  mkdirSync(RUN, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: CHAT, path: RUN, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const base = { sessionId: CHAT, at: new Date(0).toISOString() };
  const image = { mime: 'image/png', dataUrl: `data:image/png;base64,${quadrantPng(SIDE).toString('base64')}`, alt: 'sign.png', width: SIDE, height: SIDE };
  const events = [
    { type: 'session.started', provider: 'claude', externalId: 'fixture', model: 'opus', cwd: RUN, permissionMode: 'on-request' },
    { type: 'session.menu', commands: [], skills: [], models: [], permissionModes: ['on-request'], collaborationModes: [], efforts: [], agentDefinitions: [], configOptions: [], agentControls: [] },
    { type: 'session.state', state: 'idle', label: 'Ready' },
    { type: 'message.started', messageId: 'asked', role: 'user', composedHere: true },
    { type: 'image', messageId: 'asked', image },
    { type: 'message.completed', messageId: 'asked' },
  ].map((event, at) => ({ ...base, seq: at + 1, ...event })) as WbpEvent[];
  await page.addInitScript(({ chat, view }) => {
    class FixtureSocket {
      static OPEN = 1;
      readyState = FixtureSocket.OPEN;
      onmessage: ((event: MessageEvent) => void) | null = null;
      constructor(url: string) {
        if (new URL(url).searchParams.get('chat') !== chat) return;
        setTimeout(() => this.onmessage?.(new MessageEvent('message', {
          data: JSON.stringify({ tag: 'chat.snapshot', scope: chat, data: JSON.stringify(view) }),
        })), 0);
      }
      close() {}
      send() {}
    }
    Object.defineProperty(window, 'WebSocket', { value: FixtureSocket, configurable: true });
  }, { chat: CHAT, view: foldAll(events) });
  await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: [] }));
  await page.route(new RegExp(`/api/workbench/session/${CHAT}$`), (route) => route.fulfill({
    json: { sessionId: CHAT, origin: 'app', provider: 'claude', externalId: 'fixture', runningElsewhere: false, externalSession: null, title: 'Marking', cwd: RUN },
  }));
  await page.goto(`/project?id=${project.id}&chat=${CHAT}`);
  await expect(sent(page)).toBeVisible({ timeout: 60_000 });
  return () => request.delete(`/api/projects/${project.id}`);
}

const sent = (page: Page) => page.getByTestId('user-message').locator('img').first();
const thumb = (page: Page) => page.getByTestId('attachment-tray').getByTestId('attachment-thumb');
const canvas = (page: Page) => page.getByTestId('markup-canvas');

/** A place on the canvas, by its shares of the width and the height, on the screen. */
async function spot(page: Page, [x, y]: readonly [number, number]) {
  const box = (await canvas(page).boundingBox())!;
  // The image is inside the canvas's box, whose shape is the window's.
  const side = Math.min(box.width, box.height);
  return { x: box.x + (box.width - side) / 2 + side * x, y: box.y + (box.height - side) / 2 + side * y };
}

/** The colour of the draft's image at a place, as it is sent. */
const colourAt = (page: Page, x: number, y: number) => page.getByTestId('image-viewer').locator('img').first().evaluate(async (image: HTMLImageElement, [across, down]) => {
  await image.decode();
  const drawn = document.createElement('canvas');
  [drawn.width, drawn.height] = [image.naturalWidth, image.naturalHeight];
  const context = drawn.getContext('2d')!;
  context.drawImage(image, 0, 0);
  return { size: [drawn.width, drawn.height], colour: [...context.getImageData(drawn.width * across!, drawn.height * down!, 1, 1).data.slice(0, 3)] };
}, [x, y]);

/// given: a chat with an image from the user
/// when: it is added to the message from the menu that the keyboard and a right-click open, opened, drawn on with the pen and an arrow, one mark is undone, the wheel zooms in and out, and it is saved
/// then: the message has the image with the mark that is left, in the image's own size, and the sent one is as it was
test('an image of the chat is marked with a mouse', async ({ page, request }) => {
  test.setTimeout(120_000);
  const forget = await openChat(page, request);
  try {
    await sent(page).locator('xpath=ancestor::button[1]').focus();
    await page.keyboard.press('ContextMenu');
    await expect(page.getByTestId('image-menu')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('image-menu')).toHaveCount(0);
    await sent(page).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Add to message' }).click();
    await expect(thumb(page)).toHaveCount(1);
    await thumb(page).click();
    await page.getByRole('button', { name: 'Markup' }).click();
    await expect(canvas(page)).toBeVisible();
    await expect(page.getByTestId('markup-save')).toBeDisabled();

    const draw = async (from: readonly [number, number], to: readonly [number, number]) => {
      const [a, b] = [await spot(page, from), await spot(page, to)];
      await page.mouse.move(a.x, a.y);
      await page.mouse.down();
      await page.mouse.move(b.x, b.y, { steps: 6 });
      await page.mouse.up();
    };
    await page.getByTestId('markup-yellow').click();
    await draw([0.1, 0.25], [0.9, 0.25]);
    await page.getByTestId('markup-shapes').click();
    await page.getByTestId('markup-arrow').click();
    await draw([0.1, 0.75], [0.9, 0.75]);
    await expect(canvas(page)).toHaveAttribute('data-marks', '2');
    await page.screenshot({ path: SHOT('mouse'), animations: 'disabled' });
    await page.keyboard.press('Control+z');
    await expect(canvas(page)).toHaveAttribute('data-marks', '1');

    const width = async () => Math.round((await canvas(page).boundingBox())!.width);
    const fitted = await width();
    const middle = await spot(page, [0.5, 0.5]);
    await page.mouse.move(middle.x, middle.y);
    await page.mouse.wheel(0, -400);
    await expect.poll(width, 'the wheel zooms in').toBeGreaterThan(fitted * 1.2);
    await page.mouse.wheel(0, 4000);
    await expect.poll(width, 'and out again').toBe(fitted);

    await page.getByTestId('markup-save').click();
    await expect(page.getByTestId('image-markup')).toHaveCount(0);
    const marked = await colourAt(page, 0.25, 0.25);
    expect(marked.size).toEqual([SIDE, SIDE]);
    expect(marked.colour[1], 'the red quarter has a yellow line').toBeGreaterThan(150);
    expect((await colourAt(page, 0.25, 0.1)).colour[1], 'and is red beside it').toBeLessThan(120);
    expect((await colourAt(page, 0.6, 0.75)).colour, 'the arrow was undone').toEqual((await colourAt(page, 0.6, 0.9)).colour);

    await page.getByTestId('image-viewer-close').click();
    await expect(thumb(page)).toHaveCount(1);
    await sent(page).click();
    expect((await colourAt(page, 0.25, 0.25)).colour[1], 'the sent image is as it was').toBeLessThan(120);
  } finally {
    await forget();
  }
});

test.describe('with a finger', () => {
  test.use({ viewport: { width: 384, height: 854 }, hasTouch: true, isMobile: true });

  /// given: the same chat on a phone
  /// when: the image is pressed for long and added, drawn on, and Back is pressed twice; the question is answered with Keep editing, then with Discard
  /// then: lifting the finger opens nothing; the question has large buttons with a gap; the marks are kept, and then gone, and the image is still in the message
  test('an image of the chat is marked with a finger', async ({ page, request }) => {
    test.setTimeout(120_000);
    const forget = await openChat(page, request);
    try {
      const finger = await page.context().newCDPSession(page);
      const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', at?: { x: number; y: number }) =>
        finger.send('Input.dispatchTouchEvent', { type, touchPoints: at ? [{ ...at, id: 1 }] : [] });
      const box = (await sent(page).boundingBox())!;
      await touch('touchStart', { x: box.x + box.width / 2, y: box.y + box.height / 2 });
      await expect(page.getByTestId('image-menu')).toBeVisible();
      await touch('touchEnd');
      await page.waitForTimeout(300);
      await expect(page.getByTestId('image-viewer')).toHaveCount(0);
      await page.getByRole('menuitem', { name: 'Add to message' }).tap();
      await expect(thumb(page)).toHaveCount(1);
      await thumb(page).tap();
      await page.getByRole('button', { name: 'Markup' }).tap();
      await expect(canvas(page)).toBeVisible();

      const [from, to] = [await spot(page, [0.3, 0.3]), await spot(page, [0.7, 0.6])];
      await touch('touchStart', from);
      for (let step = 1; step <= 8; step += 1) await touch('touchMove', { x: from.x + ((to.x - from.x) * step) / 8, y: from.y + ((to.y - from.y) * step) / 8 });
      await touch('touchEnd');
      await expect(canvas(page)).toHaveAttribute('data-marks', '1');

      const question = page.getByRole('alertdialog');
      for (let back = 0; back < 2; back += 1) {
        await page.goBack();
        await expect(question).toBeVisible();
      }
      await page.screenshot({ path: SHOT('discard'), animations: 'disabled' });
      const [keep, discard] = [question.getByRole('button', { name: 'Keep editing' }), question.getByRole('button', { name: 'Discard' })];
      const place = async () => [(await discard.boundingBox())!, (await keep.boundingBox())!].sort((a, b) => a.y - b.y);
      // The question grows to its size as it opens.
      await expect.poll(async () => (await place()).map(({ height }) => height >= 44), 'a finger hits both').toEqual([true, true]);
      const boxes = await place();
      expect(boxes[1]!.y - boxes[0]!.y - boxes[0]!.height, 'the gap between them').toBeGreaterThanOrEqual(8);

      await keep.tap();
      await expect(question).toHaveCount(0);
      await expect(canvas(page)).toHaveAttribute('data-marks', '1');
      await page.getByTestId('markup-back').tap();
      await discard.tap();
      await expect(page.getByTestId('image-markup')).toHaveCount(0);
      await page.getByTestId('image-viewer-close').tap();
      await expect(thumb(page)).toHaveCount(1);
      await expect(page).toHaveURL(new RegExp(CHAT));
    } finally {
      await forget();
    }
  });
});
