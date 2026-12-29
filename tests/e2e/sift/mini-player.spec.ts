/** The mini player on a phone: scripts/sift-e2e.sh mini-player */
import { button, cards, expect, player, playing, sift, SHOT, test, time, watch } from './helpers';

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

/** The video is a small image at the left of the mini player, whose lower edge is at `edge`. */
async function isMini(page: Page, edge: number): Promise<void> {
  await expect(mini(page)).toBeVisible();
  await expect.poll(async () => { const { x, y, height } = await image(page); return [x, y + height, height].map(Math.round); }, { message: 'the mini player is at its place' }).toEqual([0, edge, 64]);
  await expect(button(mini(page), 'Close')).toBeInViewport();
}

/** The page of the video fills the window, without the search. */
async function isOpen(page: Page, width = 390): Promise<void> {
  await expect(mini(page)).toBeHidden();
  await expect.poll(async () => { const { x, y } = await image(page); return [x >= 0, Math.round(y)]; }).toEqual([true, 0]);
  expect((await image(page)).width).toBeLessThanOrEqual(width);
  await expect(page.getByRole('searchbox')).toBeHidden();
  await expect(page.getByTestId('sift-bar').and(page.locator(':visible'))).toHaveCount(0);
  await expect(button(player(page), 'Minimize')).toBeVisible();
}

/** One finger from a point. A step takes a frame and `wait` milliseconds. `held` runs before it is lifted. */
async function pull(page: Page, from: { x: number; y: number }, by: number, { steps = 12, wait = 0, held }: { steps?: number; wait?: number; held?: () => Promise<void> } = {}): Promise<void> {
  const touch = await page.context().newCDPSession(page);
  const send = (type: 'touchStart' | 'touchMove' | 'touchEnd', y: number) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: from.x, y, id: 1 }] });
  await send('touchStart', from.y);
  for (let step = 1; step <= steps; step += 1) {
    await send('touchMove', from.y + (by * step) / steps);
    if (wait) await page.waitForTimeout(wait);
  }
  await held?.();
  await send('touchEnd', from.y + by);
  await touch.detach();
}

const onImage = async (page: Page, across = 0.5, along = 0.5) => {
  const { x, y, width, height } = await image(page);
  return { x: x + width * across, y: y + height * along };
};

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

  await button(player(page), 'Minimize').tap();
  await expect(page).toHaveURL(/\/sift\?view=all$/);
  await isMini(page, 844 - 56);
  await expect(page).toHaveTitle(/^All videos/);
  await expect(page.getByRole('searchbox')).toBeVisible();
  await expect(mini(page)).toContainText('Bread and work');
  await expect(mini(page)).toContainText('Good Shop');
  await expect(button(player(page), 'Playback settings'), 'the page of the video is gone').toBeHidden();
  await playing(page);
  await page.screenshot({ path: SHOT('phone-mini-player') });

  await shown(page).last().scrollIntoViewIfNeeded();
  const last = (await shown(page).last().boundingBox())!;
  expect(last.y + last.height, 'the last card ends above the mini player').toBeLessThanOrEqual(844 - 56 - 64 + 1);

  await page.getByRole('tab', { name: 'Library' }).tap();
  await expect(page).toHaveURL(/view=library/);
  await playing(page);
  await button(mini(page), 'Pause').tap();
  expect(await paused(page)).toBe(true);
  await button(mini(page), 'Play').tap();
  await playing(page);

  const before = await time(page);
  await button(mini(page), 'Expand').tap();
  await expect(page).toHaveURL(/\/sift\/video\?id=/);
  await isOpen(page);
  await expect(page).toHaveTitle(/^Bread and work/);
  await playing(page);
  expect(await time(page)).toBeGreaterThanOrEqual(before);
  expect(await same(page), 'the video was never loaded again').toBe('yes');

  await button(player(page), 'Minimize').tap();
  await expect(page, 'the section that was open last').toHaveURL(/view=library/);
  await isMini(page, 844 - 56);
  await button(mini(page), 'Close').tap();
  await expect(player(page)).toHaveCount(0);
  await expect(page.locator('video')).toHaveCount(0);
});

/// given: an open video on a phone
/// when: a finger pulls the image down a little and slowly, further, and quickly; and pulls the mini player up
/// then: a little brings it back, further and quickly make it the mini player, and up opens it; meanwhile the image follows the finger and the lists show; nothing pauses
test('a finger brings the video down and up', async ({ page, request }) => {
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
      expect([Math.round(x), width < 330, width > 200], 'it becomes smaller').toEqual([0, true, true]);
      await expect(page.getByRole('tablist', { name: 'Sections' })).toBeVisible();
      await page.screenshot({ path: SHOT('phone-pulled') });
      await page.waitForTimeout(150);
    },
  });
  await expect(page).toHaveURL(/\/sift$/);
  await isMini(page, 844 - 56);

  await pull(page, await onImage(page), -300, { wait: 10 });
  await expect(page).toHaveURL(/\/sift\/video/);
  await isOpen(page);

  await pull(page, await onImage(page, 0.8), 80, { steps: 4 });
  await isMini(page, 844 - 56);
  expect(await paused(page), 'a pull is not a tap').toBe(false);
  expect(await same(page)).toBe('yes');
});

/// given: a phone on its side
/// when: a video is brought down there, from the page and from full screen, with the button and with a finger from the middle and from the side
/// then: the mini player is at the lower edge, full screen is left, and a finger on the side only changes the volume
test('a video becomes a mini player on its side and from full screen', async ({ page, request }) => {
  await sift(request, { turning001: { level: 80, duration: 120 }, turning002: { level: 70 } });
  await page.setViewportSize({ width: 844, height: 390 });
  await page.goto('/sift');
  await card(page, 'Video turning001').getByRole('link').first().tap();
  await playing(page);
  await isOpen(page, 844);
  await page.screenshot({ path: SHOT('phone-side-video') });
  await pull(page, await onImage(page), 150, { wait: 10 });
  await isMini(page, 390);
  await page.screenshot({ path: SHOT('phone-side-mini-player') });

  const fill = async () => {
    await button(mini(page), 'Expand').tap();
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
  await isMini(page, 390);
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
  await playing(page);

  await fill();
  await button(player(page), 'Minimize').tap();
  await isMini(page, 390);
  await page.setViewportSize({ width: 390, height: 844 });
  await isMini(page, 844 - 56);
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
  await button(player(page), 'Minimize').tap();
  await isMini(page, 844 - 56);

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
  await isMini(page, 844 - 56);
  await expect(mini(page)).toContainText('Video backing008');
  await expect(other, 'the list is where it was left').toBeInViewport();
  await expect(page.locator('video')).toHaveCount(1);

  await button(mini(page), 'Expand').tap();
  await isOpen(page);
  await page.goBack();
  await isMini(page, 844 - 56);
  await expect(other).toBeInViewport();
});

/// given: the address of a video, opened by itself, and a video that cannot be played
/// when: each is brought down
/// then: the lists open and the first one plays on, and the other one is closed
test('a video that was opened by its address', async ({ page, request }) => {
  await sift(request, { address001: { level: 80, duration: 120 }, broken0001: { level: 70 } });
  await watch(page, 'address001', '&tab=score');
  await mark(page);
  await button(player(page), 'Minimize').tap();
  await expect(page).toHaveURL(/\/sift$/);
  await isMini(page, 844 - 56);
  await expect(shown(page).first()).toBeVisible();
  expect(await same(page)).toBe('yes');
  await button(mini(page), 'Expand').tap();
  await isOpen(page);
  await expect(page.getByRole('tab', { name: 'Score' })).toHaveAttribute('aria-selected', 'true');

  await page.goto('/sift/video?id=yt:nowhere0001');
  await expect(page.getByText('Couldn’t load this video.')).toBeVisible();
  await button(player(page), 'Minimize').tap();
  await expect(shown(page).first()).toBeVisible();
  await expect(player(page)).toHaveCount(0);
});
