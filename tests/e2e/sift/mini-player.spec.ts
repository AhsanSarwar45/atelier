/** The mini player on a phone: scripts/sift-e2e.sh mini-player */
import { hear, insideTheApp, messages } from '../fixture-android-app';
import { button, cards, expect, player, playing, shows, sift, SHOT, test, time, watch } from './helpers';

import type { Locator, Page } from '@playwright/test';

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

/** The cards that are seen: a video that is brought down keeps those of its page. */
const shown = (page: Page) => cards(page).and(page.locator(':visible'));
const card = (page: Page, title: string) => shown(page).filter({ hasText: title });
const mini = (page: Page): Locator => page.getByRole('group', { name: 'Mini player' });
const image = async (page: Page) => (await page.locator('video').boundingBox())!;
const paused = (page: Page) => page.evaluate(() => document.querySelector('video')!.paused);

/** The media element is the one that `mark` saw, so the video was not loaded again. */
const mark = (page: Page) => page.evaluate(() => { document.querySelector('video')!.dataset.same = 'yes'; });
const same = (page: Page) => page.evaluate(() => document.querySelector('video')?.dataset.same);

/** The size of the mini player at first, and what is between it and the edges, the top bar and the sections. */
const [WIDTH, HEIGHT, MARGIN] = [208, 117, 8];
const SECTIONS = 56;

/** Only the video is left, in a corner, over the lists. */
async function isMini(page: Page, corner: { right?: boolean; low?: boolean } = {}, width = WIDTH): Promise<void> {
  const { right = true, low = true } = corner;
  const window = page.viewportSize()!;
  const upright = window.width < window.height;
  const height = (width * 9) / 16;
  const place = [
    right ? window.width - MARGIN - width : MARGIN,
    low ? window.height - MARGIN - height - (upright ? SECTIONS : 0) : MARGIN + (upright ? 57 : 96),
    width,
    height,
  ].map(Math.round);
  await expect(mini(page)).toBeVisible();
  for (const [what, box] of [['the image', () => image(page)], ['the buttons', async () => (await mini(page).boundingBox())!]] as const) {
    await expect.poll(async () => { const { x, y, width: wide, height: high } = await box(); return [x, y, wide, high].map(Math.round); }, { message: `${what} at its place` }).toEqual(place);
  }
  await expect(button(mini(page), 'Close')).toBeInViewport();
  expect(await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest('[data-testid="video-sheet"]') !== null, [place[0] - 4, place[1] + 20]), 'nothing else of its page is there').toBe(false);
}

/** The end of the list can be scrolled to above a height. */
async function endsAbove(page: Page, height: number): Promise<void> {
  await expect.poll(async () => {
    await shown(page).last().evaluate((part) => {
      let list = part.parentElement!;
      while (getComputedStyle(list).overflowY !== 'auto') list = list.parentElement!;
      list.scrollTop = list.scrollHeight;
    });
    const { y, height: high } = (await shown(page).last().boundingBox())!;
    return y + high;
  }, { message: 'the last card ends above the mini player' }).toBeLessThanOrEqual(height);
}

/** The page of the video fills the window, without the search. */
async function isOpen(page: Page, width = 390): Promise<void> {
  await expect(mini(page)).toBeHidden();
  await expect.poll(async () => { const { x, y } = await image(page); return [x >= 0, Math.round(y)]; }).toEqual([true, 0]);
  expect((await image(page)).width).toBeLessThanOrEqual(width);
  await expect(page.getByRole('searchbox')).toBeHidden();
  await expect(page.getByTestId('sift-bar').and(page.locator(':visible'))).toHaveCount(0);
  await expect(player(page).getByLabel('Minimize')).toBeAttached();
}

/** Presses a button that lies on the image. A tap on the image shows it, when it has gone away. */
async function tapOverVideo(page: Page, name: 'Minimize' | 'Videos'): Promise<void> {
  const on = button(player(page), name);
  await expect(async () => {
    if ((await shows(on)) === 0) await page.touchscreen.tap(...(Object.values(await onImage(page)) as [number, number]));
    await on.tap({ timeout: 500 });
  }).toPass({ timeout: 10_000 });
}

/** Whether the controls of the mini player show. */
const controls = (page: Page) => mini(page).getByTestId('mini-player-controls');
const shownNow = (page: Page) => controls(page).getAttribute('data-shown');

/** Presses a control of the mini player, after a tap on the image has shown it. */
async function tapMini(page: Page, name: 'Pause' | 'Play' | 'Expand' | 'Close'): Promise<void> {
  await expect(async () => {
    if ((await shownNow(page)) !== 'yes') await page.touchscreen.tap(...(Object.values(await onImage(page)) as [number, number]));
    await expect(controls(page)).toHaveAttribute('data-shown', 'yes', { timeout: 300 });
    await button(mini(page), name).tap({ timeout: 500 });
  }).toPass({ timeout: 10_000 });
}

/** One finger from a point. A step takes a frame and `wait` milliseconds. `held` runs before it is lifted. */
async function pull(page: Page, from: { x: number; y: number }, by: number | { x: number; y: number }, { steps = 12, wait = 0, held }: { steps?: number; wait?: number; held?: () => Promise<void> } = {}): Promise<void> {
  const way = typeof by === 'number' ? { x: 0, y: by } : by;
  const touch = await page.context().newCDPSession(page);
  const send = (type: 'touchStart' | 'touchMove' | 'touchEnd', share: number) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: from.x + way.x * share, y: from.y + way.y * share, id: 1 }] });
  await send('touchStart', 0);
  for (let step = 1; step <= steps; step += 1) {
    await send('touchMove', step / steps);
    if (wait) await page.waitForTimeout(wait);
  }
  await held?.();
  await send('touchEnd', 1);
  await touch.detach();
}

const onImage = async (page: Page, across = 0.5, along = 0.5) => {
  const { x, y, width, height } = await image(page);
  return { x: x + width * across, y: y + height * along };
};

/// given: a video that plays as the mini player
/// when: it is left alone, tapped where Pause is, left alone, tapped, paused, and tapped beside the controls
/// then: only the video shows until it is tapped, and that tap does nothing else; the controls and the Expand icon go away by themselves, but stay while it is paused; the last tap opens the page of the video
test('the mini player shows its controls when it is tapped', async ({ page, request }) => {
  await sift(request, { tapping001: { level: 80, duration: 120 }, tapping002: { level: 70 } });
  await page.goto('/sift');
  await card(page, 'Video tapping001').getByRole('link').first().tap();
  await playing(page);
  await tapOverVideo(page, 'Minimize');
  await isMini(page);
  const opacity = () => controls(page).evaluate((part) => Number(getComputedStyle(part).opacity));
  await expect.poll(opacity, { message: 'only the video shows' }).toBe(0);
  await page.screenshot({ path: SHOT('phone-mini-player-at-rest') });

  await page.touchscreen.tap(...(Object.values(await onImage(page, 0.1, 0.18)) as [number, number]));
  await expect.poll(opacity).toBe(1);
  expect(await paused(page), 'the first tap only shows the controls').toBe(false);
  await expect(page).toHaveURL(/\/sift$/);
  await expect(mini(page).getByTestId('mini-player-expand-icon')).toBeInViewport({ ratio: 1 });
  await page.screenshot({ path: SHOT('phone-mini-player-controls') });
  await expect.poll(opacity, { message: 'they go away by themselves' }).toBe(0);

  await tapMini(page, 'Pause');
  expect(await paused(page)).toBe(true);
  await page.waitForTimeout(3500);
  expect(await opacity(), 'they stay while it is paused').toBe(1);
  await page.touchscreen.tap(...(Object.values(await onImage(page, 0.8, 0.8)) as [number, number]));
  await expect(page).toHaveURL(/\/sift\/video/);
  await isOpen(page);
});

/// given: a list of videos on a phone
/// when: a video is opened, brought down with the button, the section is changed, it is paused and played there, and it is brought up again and closed
/// then: the page of the video has no search; brought down, the same video plays on at the lower edge above the sections, with the lists as they were; tapped, it is open again at the same moment; Close ends it
test('a video becomes a mini player', async ({ page, request }) => {
  await sift(request, { bringing01: { level: 80, title: 'Bread and work', channel: 'Good Shop', duration: 120 }, bringing02: { level: 70 } });
  await page.goto('/sift?view=all');
  await card(page, 'Bread and work').getByRole('link').first().tap();
  await playing(page);
  await isOpen(page);
  await mark(page);
  await page.screenshot({ path: SHOT('phone-video') });

  await tapOverVideo(page, 'Minimize');
  await expect(page).toHaveURL(/\/sift\?view=all$/);
  await isMini(page);
  await expect(page).toHaveTitle(/^All videos/);
  await expect(page.getByRole('searchbox')).toBeVisible();
  await expect(mini(page)).toHaveAccessibleName('Mini player: Bread and work');
  await expect(mini(page), 'only the video shows').toHaveText('');
  await expect(button(player(page), 'Playback settings'), 'the page of the video is gone').toBeHidden();
  await playing(page);
  await page.screenshot({ path: SHOT('phone-mini-player') });

  await endsAbove(page, 844 - SECTIONS - MARGIN - HEIGHT);

  await page.getByRole('tab', { name: 'Library' }).tap();
  await expect(page).toHaveURL(/view=library/);
  await playing(page);
  await tapMini(page, 'Pause');
  expect(await paused(page)).toBe(true);
  await tapMini(page, 'Play');
  await playing(page);

  const before = await time(page);
  await tapMini(page, 'Expand');
  await expect(page).toHaveURL(/\/sift\/video\?id=/);
  await isOpen(page);
  await expect(page).toHaveTitle(/^Bread and work/);
  await playing(page);
  expect(await time(page)).toBeGreaterThanOrEqual(before);
  expect(await same(page), 'the video was never loaded again').toBe('yes');

  await tapOverVideo(page, 'Minimize');
  await expect(page, 'the section that was open last').toHaveURL(/view=library/);
  await isMini(page);
  await tapMini(page, 'Close');
  await expect(player(page)).toHaveCount(0);
  await expect(page.locator('video')).toHaveCount(0);
});

/// given: an open video on a phone
/// when: a finger pulls the image down a little and slowly, further, and quickly
/// then: a little brings it back, further and quickly make it the mini player; meanwhile the image follows the finger and the lists show; nothing pauses
test('a finger brings the video down', async ({ page, request }) => {
  await sift(request, { pulling001: { level: 80, duration: 120 }, pulling002: { level: 70 } });
  await page.goto('/sift');
  await card(page, 'Video pulling001').getByRole('link').first().tap();
  await playing(page);
  await mark(page);

  await pull(page, await onImage(page), 90, { wait: 30, held: () => page.waitForTimeout(150) });
  await isOpen(page);
  await expect(page).toHaveURL(/\/sift\/video/);

  await pull(page, await onImage(page), 300, {
    wait: 10,
    held: async () => {
      const { x, y, width } = await image(page);
      expect(y, 'it follows the finger').toBeGreaterThan(230);
      expect(y, 'it follows the finger').toBeLessThanOrEqual(300);
      expect([x > 50, x < 90, width < 330, width > 300], 'it goes to the corner and becomes smaller').toEqual([true, true, true, true]);
      await expect(page.getByRole('tablist', { name: 'Sections' })).toBeVisible();
      await page.screenshot({ path: SHOT('phone-pulled') });
      await page.waitForTimeout(150);
    },
  });
  await expect(page).toHaveURL(/\/sift$/);
  await isMini(page);

  await tapMini(page, 'Expand');
  await expect(page).toHaveURL(/\/sift\/video/);
  await isOpen(page);

  await pull(page, await onImage(page, 0.8), 80, { steps: 4 });
  await isMini(page);
  expect(await paused(page), 'a pull is not a tap').toBe(false);
  expect(await same(page)).toBe('yes');
});

/// given: the mini player
/// when: a finger moves it slowly to the other side, flicks it up from its Pause button, and moves it a little; two fingers spread; it is tapped, and brought down again
/// then: it follows the finger and rests in the nearest corner, or the one it was flicked to; it becomes larger, and the lists leave room for that; it plays all the time; it comes down to the side it was on
test('a finger moves the mini player to another corner, and two change its size', async ({ page, request }) => {
  await sift(request, Object.fromEntries(['moving0001', 'moving0002', 'moving0003', 'moving0004'].map((id) => [id, { level: 80, duration: 120 }])));
  await page.goto('/sift?view=all');
  await card(page, 'Video moving0001').getByRole('link').first().tap();
  await playing(page);
  await tapOverVideo(page, 'Minimize');
  await isMini(page);

  await pull(page, await onImage(page), { x: -160, y: -60 }, {
    wait: 5,
    held: async () => {
      await page.waitForTimeout(150);
      const { x, y } = await image(page);
      expect([Math.round(x), Math.round(y)], 'it follows the finger').toEqual([390 - MARGIN - WIDTH - 160, 844 - SECTIONS - MARGIN - HEIGHT - 60]);
    },
  });
  await isMini(page, { right: false });
  await pull(page, await onImage(page, 0.1, 0.2), -150, { steps: 4 });
  await isMini(page, { right: false, low: false });
  expect(await paused(page), 'moving it is not a press on Pause').toBe(false);
  await page.screenshot({ path: SHOT('phone-mini-player-moved') });
  await pull(page, await onImage(page), 40, { wait: 20, held: () => page.waitForTimeout(150) });
  await isMini(page, { right: false, low: false });
  await pull(page, await onImage(page), 560, { wait: 5 });
  await isMini(page, { right: false });

  const touch = await page.context().newCDPSession(page);
  const { x, y } = await onImage(page);
  const spread = (type: 'touchStart' | 'touchMove', by: number) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: [{ x: x - by, y, id: 1 }, { x: x + by, y, id: 2 }] });
  await spread('touchStart', 40);
  for (const by of [45, 50, 55, 60]) await spread('touchMove', by);
  await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  await touch.detach();
  await isMini(page, { right: false }, WIDTH * 1.5);
  await endsAbove(page, 844 - SECTIONS - MARGIN - HEIGHT * 1.5);
  await playing(page);

  await tapMini(page, 'Expand');
  await isOpen(page);
  await tapOverVideo(page, 'Minimize');
  await isMini(page, { right: false }, WIDTH * 1.5);
});

/// given: a phone on its side
/// when: a video is brought down there, from the page and from full screen, with the button and with a finger from the middle and from the side
/// then: the mini player is in the lower corner, full screen is left, and a finger on the side only changes the volume
test('a video becomes a mini player on its side and from full screen', async ({ page, request }) => {
  await sift(request, { turning001: { level: 80, duration: 120 }, turning002: { level: 70 } });
  await page.setViewportSize({ width: 844, height: 390 });
  await page.goto('/sift');
  await card(page, 'Video turning001').getByRole('link').first().tap();
  await playing(page);
  await isOpen(page, 844);
  await page.screenshot({ path: SHOT('phone-side-video') });
  await pull(page, await onImage(page), 150, { wait: 10 });
  await isMini(page);
  await page.screenshot({ path: SHOT('phone-side-mini-player') });

  const fill = async () => {
    await tapMini(page, 'Expand');
    await isOpen(page, 844);
    await button(player(page), 'Full screen').tap();
    await expect.poll(async () => (await image(page)).height).toBe(390);
  };
  await fill();
  await pull(page, { x: 844 * 0.8, y: 150 }, 100, { wait: 5 });
  expect(await page.evaluate(() => document.querySelector('video')!.volume)).toBeLessThan(0.9);
  expect((await image(page)).height, 'still in full screen').toBe(390);
  await pull(page, { x: 422, y: 150 }, 40, { wait: 30, held: () => page.waitForTimeout(150) });
  await expect.poll(async () => Math.round((await image(page)).y), { message: 'a little brings it back' }).toBe(0);
  expect((await image(page)).height, 'still in full screen').toBe(390);
  await page.screenshot({ path: SHOT('phone-side-full-screen') });
  await pull(page, { x: 422, y: 100 }, 200, { wait: 5 });
  await isMini(page);
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
  await playing(page);

  await fill();
  await tapOverVideo(page, 'Minimize');
  await isMini(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await isMini(page);
  await playing(page);
});

/// given: a video as the mini player
/// when: another video is opened from the list, Back is pressed, and Back again after it was brought up
/// then: the other video opens in its place, Back brings it down, and the list is where it was left
test('Back brings a video down, and another one takes its place', async ({ page, request }) => {
  await sift(request, Object.fromEntries(Array.from({ length: 14 }, (_, at) => [`backing${String(at).padStart(3, '0')}`, { level: 90 - at, duration: 120 }])));
  await page.goto('/sift');
  await card(page, 'Video backing000').getByRole('link').first().tap();
  await playing(page);
  await tapOverVideo(page, 'Minimize');
  await isMini(page);

  const other = card(page, 'Video backing008');
  await expect(async () => {
    await shown(page).last().scrollIntoViewIfNeeded();
    await expect(other).toHaveCount(1, { timeout: 200 });
  }).toPass({ timeout: 10_000 });
  await other.scrollIntoViewIfNeeded();
  await other.getByRole('link').first().tap();
  await isOpen(page);
  await expect(page.getByRole('heading', { name: 'Video backing008' })).toBeVisible();
  await playing(page);
  await page.goBack();
  await isMini(page);
  await expect(mini(page)).toHaveAccessibleName('Mini player: Video backing008');
  await expect(other, 'the list is where it was left').toBeInViewport();
  await expect(page.locator('video')).toHaveCount(1);

  await tapMini(page, 'Expand');
  await isOpen(page);
  await page.goBack();
  await isMini(page);
  await expect(other).toBeInViewport();
});

/// given: the address of a video, opened by itself, and a video that cannot be played
/// when: each is brought down
/// then: the lists open and the first one plays on, and the other one is closed
test('a video that was opened by its address', async ({ page, request }) => {
  await sift(request, { address001: { level: 80, duration: 120 }, broken0001: { level: 70 } });
  await watch(page, 'address001', '&tab=score');
  await mark(page);
  await tapOverVideo(page, 'Minimize');
  await expect(page).toHaveURL(/\/sift$/);
  await isMini(page);
  await expect(shown(page).first()).toBeVisible();
  expect(await same(page)).toBe('yes');
  await tapMini(page, 'Expand');
  await isOpen(page);
  await expect(page.getByRole('tab', { name: 'Score' })).toHaveAttribute('aria-selected', 'true');

  await page.goto('/sift/video?id=yt:nowhere0001');
  await expect(page.getByText('Couldn’t load this video.')).toBeVisible();
  await tapOverVideo(page, 'Minimize');
  await expect(shown(page).first()).toBeVisible();
  await expect(player(page)).toHaveCount(0);
});

/** It is in the lower right corner, between the last message and the message box of a chat, which is at its end. */
async function isInChat(page: Page, last: Locator): Promise<void> {
  await expect(mini(page)).toBeVisible();
  const place = async () => {
    const [{ x, y, width, height }, box, message] = [await image(page), (await messageBox(page).boundingBox())!, (await last.boundingBox())!];
    return { side: Math.round(x + width), overBox: y + height > box.y, farFromBox: y + height < box.y - 40, overMessage: y < message.y + message.height, farFromMessage: y > message.y + message.height + 60 };
  };
  await expect.poll(place).toEqual({ side: 390 - MARGIN, overBox: false, farFromBox: false, overMessage: false, farFromMessage: false });
  await expect(page.getByTestId('back-to-now')).toHaveAttribute('data-shown', 'no');
}
const messageBox = (page: Page) => page.getByTestId('chat-tab').getByRole('textbox', { name: /message/i });
const replies = (page: Page) => page.getByTestId('transcript').getByText(/He explains this at/);

/** A video brought down over the chat about it, whose first message is longer than the window. The user went there through the projects. */
async function downInChat(page: Page, request: Parameters<typeof sift>[0], id: string): Promise<string> {
  const api = await sift(request, { [`${id}1`]: { level: 80, title: 'Bread and work', duration: 120 }, [`${id}2`]: { level: 70, title: 'Rain', duration: 120 } });
  const { id: chat } = await api.post(`videos/yt:${id}1/chats`, { text: Array.from({ length: 60 }, (_, at) => `Line ${at + 1} of the question`).join('\n\n') });
  await page.goto('/');
  await page.getByTestId('shell-menu').tap();
  await page.getByRole('menuitem', { name: 'Sift' }).tap();
  await card(page, 'Bread and work').getByRole('link').first().tap();
  await playing(page);
  await mark(page);
  await tapOverVideo(page, 'Minimize');
  await isMini(page);
  await page.getByTestId('sift-bar').getByRole('link').first().tap();
  await expect(page).toHaveURL(/\/$/);
  await expect(mini(page)).toBeInViewport({ ratio: 1 });
  await page.getByTestId('project-card').first().tap();
  await page.getByTestId('chat-rail-toggle').tap();
  await page.getByTestId('chat-rail').getByTestId('row-name').first().tap();
  await expect(page).toHaveURL(new RegExp(`/project\\?.*chat=${chat}`));
  await expect(replies(page)).toBeVisible();
  return page.url();
}

/// given: a video that plays, and a chat with a long message
/// when: the user leaves Sift for the projects, opens the chat, writes a message of several lines, opens the video there, goes back with Back and with Minimize, and sends the message
/// then: the same video plays all the time, between the last message and the message box; it opens over the chat, which is as it was afterwards, at the same address
test('a video plays on while the user goes to a chat', async ({ page, request }) => {
  test.setTimeout(60_000);
  const chat = await downInChat(page, request, 'leaving00');
  await isInChat(page, replies(page));
  await expect(page).toHaveTitle(/Sift/);
  await page.screenshot({ path: SHOT('phone-mini-player-chat') });
  const single = (await image(page)).y;
  await messageBox(page).tap();
  for (const line of ['What does he', 'mean by', 'that?']) {
    if (line !== 'What does he') await page.keyboard.press('Shift+Enter');
    await page.keyboard.insertText(line);
  }
  await isInChat(page, replies(page));
  expect((await image(page)).y, 'the message box pushes it up').toBeLessThan(single - 20);

  for (const back of [() => page.goBack(), () => tapOverVideo(page, 'Minimize')]) {
    const before = await time(page);
    await tapMini(page, 'Expand');
    await isOpen(page);
    await expect(messageBox(page)).toBeHidden();
    await expect(page).toHaveURL(chat);
    await playing(page);
    expect(await time(page)).toBeGreaterThanOrEqual(before);
    await back();
    await isInChat(page, replies(page));
    await expect(page).toHaveURL(chat);
    await expect(messageBox(page)).toContainText('that?');
  }
  await page.getByTestId('chat-tab').getByRole('button', { name: 'Send' }).tap();
  await expect(replies(page)).toHaveCount(2, { timeout: 30_000 });
  await isInChat(page, replies(page).last());
  await playing(page);
  expect(await same(page), 'the video was never loaded again').toBe('yes');
});

/// given: a video that was brought down over the chat about it
/// when: it is opened there, another tab of its page and another video are chosen, the settings are opened, the chat's link to its video is followed, and the mini player is closed over the chat
/// then: only the video changes, and the chat stays below; it plays on over the settings; the link opens the video in Sift; closed, it is gone and the chat uses the whole height
test('the page of a video over a chat', async ({ page, request }) => {
  test.setTimeout(60_000);
  const chat = await downInChat(page, request, 'staying00');
  await tapMini(page, 'Expand');
  await isOpen(page);
  await page.getByRole('tab', { name: 'Score' }).tap();
  await expect(page.getByRole('tab', { name: 'Score' })).toHaveAttribute('aria-selected', 'true');
  await expect(page).toHaveURL(chat);
  await card(page, 'Rain').getByRole('link').first().tap();
  await expect(page.getByRole('heading', { name: 'Rain' })).toBeVisible();
  await expect(page).toHaveURL(chat);
  await playing(page);
  await tapOverVideo(page, 'Minimize');
  await isInChat(page, replies(page));
  await expect(mini(page)).toHaveAccessibleName('Mini player: Rain');

  await page.getByTestId('shell-menu').tap();
  await page.getByTestId('shell-menu-settings').tap();
  await expect(page).toHaveURL(/\/settings/);
  await expect(mini(page)).toBeInViewport({ ratio: 1 });
  await playing(page);
  await page.screenshot({ path: SHOT('phone-mini-player-settings') });
  await page.goBack();
  await isInChat(page, replies(page));

  await page.getByTestId('chat-page').tap();
  await expect(page).toHaveURL(/\/sift\/video\?id=yt(:|%3A)staying001/);
  await isOpen(page);
  await expect(page.getByRole('heading', { name: 'Bread and work' })).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(chat);
  await isInChat(page, replies(page));
  await tapMini(page, 'Close');
  await expect(page.locator('video')).toHaveCount(0);
  await expect.poll(async () => { const [message, box] = [(await replies(page).boundingBox())!, (await messageBox(page).boundingBox())!]; return box.y - message.y - message.height; }, { message: 'no room is left free' }).toBeLessThan(70);
});

/// given: a video that was brought down over the chat about it
/// when: it is opened there and left alone, its image is tapped, it is paused and left alone, it plays on and Videos is pressed; it is opened from the videos; and Back is pressed there
/// then: the buttons on the image go away while it plays, a tap shows them and does not pause it, and they stay while it is paused; Videos shows the videos with the same video over them; from the videos there is only Minimize; Back is the chat
test('the buttons on the image, and the way to the videos', async ({ page, request }) => {
  test.setTimeout(60_000);
  const chat = await downInChat(page, request, 'choosing0');
  await tapMini(page, 'Expand');
  await isOpen(page);
  const [minimise, videos] = [button(player(page), 'Minimize'), button(player(page), 'Videos')];
  await expect.poll(() => shows(videos), 'they go away by themselves').toBe(0);
  expect(await shows(minimise)).toBe(0);
  const place = (await minimise.boundingBox())!;
  expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x + 20, y + 20)?.getAttribute('data-testid'), place), 'and take no touches').toBe('surface');
  await page.screenshot({ path: SHOT('phone-video-alone') });
  await page.touchscreen.tap(...(Object.values(await onImage(page)) as [number, number]));
  await expect.poll(() => shows(videos)).toBe(1);
  expect(await shows(minimise)).toBe(1);
  expect(await paused(page), 'a tap does not pause it').toBe(false);
  await page.screenshot({ path: SHOT('phone-video-buttons') });
  await button(player(page), 'Pause').tap();
  await page.waitForTimeout(3000);
  expect(await shows(videos), 'they stay while it is paused').toBe(1);
  await button(player(page), 'Play').tap();
  await playing(page);

  await tapOverVideo(page, 'Videos');
  await expect(page).toHaveURL(/\/sift(\?view=\w+)?$/);
  await isMini(page);
  await expect(card(page, 'Rain')).toBeVisible();
  await playing(page);
  expect(await same(page), 'the video was never loaded again').toBe('yes');
  await page.screenshot({ path: SHOT('phone-videos-from-chat') });

  await tapMini(page, 'Expand');
  await isOpen(page);
  await expect(player(page).getByLabel('Videos', { exact: true })).toHaveCount(0);
  await tapOverVideo(page, 'Minimize');
  await isMini(page);
  await page.goBack();
  await expect(page).toHaveURL(chat);
  await isInChat(page, replies(page));
});

/** The app was told this about the video last. */
const told = async (page: Page) => (await messages(page)).filter((one) => one.type === 'video').at(-1);

/** The window is only the video, without a button or a word. */
async function isAlone(page: Page): Promise<void> {
  const window = page.viewportSize()!;
  await expect.poll(async () => { const { x, y, width, height } = await image(page); return [x, y, width, height].map(Math.round); }).toEqual([0, 0, window.width, window.height]);
  for (const role of ['button', 'link', 'textbox', 'tab', 'slider', 'heading'] as const) {
    await expect(page.getByRole(role).and(page.locator(':visible')), `no ${role} shows`).toHaveCount(0);
  }
  const lies = await page.locator('video').evaluate((video) => {
    const root = video.closest('[aria-label="Video player"]')!;
    // What takes no touch is not found by its place.
    const all = document.head.appendChild(document.createElement('style'));
    all.textContent = '* { pointer-events: auto !important; }';
    const found = [0.05, 0.5, 0.95].flatMap((x) => [0.05, 0.5, 0.95].map((y) => { const on = document.elementFromPoint(innerWidth * x, innerHeight * y); return root.contains(on) || on?.outerHTML.slice(0, 200); }));
    all.remove();
    return found;
  });
  expect(lies, 'nothing lies on it').toEqual(Array(9).fill(true));
}

/// given: the Android app, which shows Atelier in a small window over other apps while the user is elsewhere
/// when: that window opens and closes over an open video, the mini player over Sift and over a chat, and full screen; its button pauses and plays the video; the video is closed
/// then: the app knows the size and the place of the video and whether it plays; the window is only the video, which plays on; afterwards everything is as it was
test('the video floats over other apps', async ({ page, request }) => {
  test.setTimeout(60_000);
  await insideTheApp(page);
  const chat = await downInChat(page, request, 'floating0');
  const [wide, small] = [page.viewportSize()!, { width: 240, height: 135 }];
  const float = async (shot?: string, size = small) => {
    await page.setViewportSize(size);
    await hear(page, { type: 'floating', floating: true });
    await isAlone(page);
    await playing(page);
    if (shot) await page.screenshot({ path: SHOT(shot) });
  };
  const back = async (size = wide) => {
    await page.setViewportSize(size);
    await hear(page, { type: 'floating', floating: false });
  };
  const place = async () => { const { x, y, width, height } = await image(page); return { x, y, width, height }; };
  const near = async () => {
    const [{ box }, at] = [(await told(page)) as { box: Awaited<ReturnType<typeof place>> }, await place()];
    return (['x', 'y', 'width', 'height'] as const).every((side) => Math.abs(box[side] - at[side]) <= 2);
  };

  await isInChat(page, replies(page));
  await expect.poll(near, { message: 'the app knows where the mini player is' }).toBe(true);
  expect(await told(page)).toMatchObject({ playing: true, ...(await page.evaluate(() => { const { videoWidth: width, videoHeight: height } = document.querySelector('video')!; return { width, height }; })) });
  await float('phone-floating');
  await hear(page, { type: 'playback', play: false });
  await expect.poll(() => paused(page)).toBe(true);
  await expect.poll(async () => (await told(page))?.playing).toBe(false);
  expect(await told(page), 'the place is kept from before').not.toHaveProperty('box');
  await hear(page, { type: 'playback', play: true });
  await playing(page);
  await expect.poll(async () => (await told(page))?.playing).toBe(true);
  await back();
  await isInChat(page, replies(page));
  await expect(page).toHaveURL(chat);

  await tapMini(page, 'Expand');
  await isOpen(page);
  await expect.poll(near, { message: 'the app knows where the open video is' }).toBe(true);
  await float();
  await back();
  await isOpen(page);
  await expect(button(player(page), 'Playback settings')).toBeVisible();

  const side = { width: wide.height, height: wide.width };
  await page.setViewportSize(side);
  await button(player(page), 'Full screen').tap();
  await expect.poll(async () => (await image(page)).height).toBe(wide.width);
  // Chromium keeps the size of a window that is in full screen.
  await float(undefined, side);
  await back(side);
  await expect(button(player(page), 'Exit full screen'), 'full screen again').toBeVisible();
  await tapOverVideo(page, 'Minimize');
  await page.setViewportSize(wide);
  await isInChat(page, replies(page));

  expect(await same(page), 'the video was never loaded again').toBe('yes');
  await tapMini(page, 'Close');
  await expect.poll(async () => (await told(page))?.playing).toBe(false);
});

/** What the app keeps for the icon of a side: the address the page told it last. */
const leftAt = async (page: Page, side: string) => (await messages(page)).filter((one) => one.type === 'left' && one.side === side).at(-1)?.href as string | undefined;
const press = async (page: Page, side: 'atelier' | 'sift') => hear(page, { type: 'side', side, href: (await leftAt(page, side)) ?? (side === 'sift' ? '/sift' : '/') });

/// given: the Android app with its two icons, a video that was brought down in Sift, and a chat
/// when: the icons are pressed in turn, also twice, while the video is open over the chat, in full screen and after it was closed
/// then: Atelier's opens the chat and Sift's opens the lists or the video, whichever was open last; the same video plays all the time
test('each icon of the app opens its side where it was left', async ({ page, request }) => {
  test.setTimeout(60_000);
  await insideTheApp(page);
  const chat = await downInChat(page, request, 'switching');
  const inChat = async () => {
    await expect(page).toHaveURL(chat);
    await isInChat(page, replies(page));
  };
  const onVideo = async () => {
    await expect(page).toHaveURL(/\/sift\/video\?id=yt(:|%3A)switching1/);
    await isOpen(page);
  };

  for (const _ of ['pressed', 'pressed again']) {
    await press(page, 'sift');
    await expect(page).toHaveURL(/\/sift$/);
    await isMini(page);
  }
  for (const _ of ['pressed', 'pressed again']) {
    await press(page, 'atelier');
    await inChat();
  }

  await tapMini(page, 'Expand');
  await isOpen(page);
  await press(page, 'atelier');
  await inChat();
  for (const _ of ['pressed', 'pressed again']) {
    await press(page, 'sift');
    await onVideo();
  }
  await press(page, 'atelier');
  await inChat();
  await press(page, 'sift');
  await onVideo();
  await button(player(page), 'Full screen').tap();
  await expect.poll(() => page.evaluate(() => document.fullscreenElement !== null)).toBe(true);
  await press(page, 'atelier');
  await inChat();
  expect(await page.evaluate(() => document.fullscreenElement), 'full screen is left').toBeNull();
  await playing(page);
  expect(await same(page), 'the video was never loaded again').toBe('yes');

  await tapMini(page, 'Close');
  await press(page, 'sift');
  await expect(page).toHaveURL(/\/sift$/);
  await expect(shown(page).first()).toBeVisible();
  await expect(page.locator('video')).toHaveCount(0);

  // Android ended the app, and Sift's icon starts it.
  await page.goto('/sift/video?id=yt:switching2');
  await playing(page);
  await expect.poll(() => leftAt(page, 'sift')).toMatch(/^\/sift\/video\?id=yt(:|%3A)switching2/);
  expect(await leftAt(page, 'atelier'), 'the app still has the address of the chat').toBeUndefined();
  await hear(page, { type: 'side', side: 'atelier', href: chat.slice(new URL(chat).origin.length) });
  await inChat();
  await playing(page);
});
