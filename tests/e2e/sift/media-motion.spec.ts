/** Sift navigation and playback continuity. Run with scripts/sift-e2e.sh media-motion. */
import { chromium, type APIRequestContext, type Page } from '@playwright/test';

import { button, expect, player, playing, sift, test as base, watch } from './helpers';

const test = process.env.CDP_URL ? base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
}) : base;

test.beforeEach(async ({ page }) => {
  await page.route('https://i.ytimg.com/**', (route) => route.fulfill({
    contentType: 'image/svg+xml',
    body: '<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360"><rect width="640" height="360" fill="teal"/></svg>',
  }));
});

// Observe what is on screen, including transitions that finish before playback starts.
async function observe(page: Page) {
  const sample = await page.evaluateHandle(() => {
    const effects = new Set<string>();
    const widths = new Set<number>();
    const closing = new Set<Animation>();
    const exitOpacity: number[] = [];
    let frame: number;
    function read() {
      for (const animation of document.getAnimations()) {
        const target = (animation.effect as KeyframeEffect)?.target;
        if (target instanceof HTMLCanvasElement) effects.add(animation.id);
        if (animation.id === 'atelier-video-panel' && target instanceof HTMLElement && target.inert && !closing.has(animation)) {
          closing.add(animation);
          // Between the last keyframe and React unmounting the panel, its
          // underlying style must not paint an opaque frame again.
          void animation.finished.then(() => {
            exitOpacity.push(target.isConnected ? Number(getComputedStyle(target).opacity) : 0);
          }, () => {});
        }
      }
      const video = document.querySelector('video');
      if (video) widths.add(Math.round(video.getBoundingClientRect().width));
      frame = requestAnimationFrame(read);
    }
    read();
    return () => {
      cancelAnimationFrame(frame);
      return { effects: [...effects], widths: [...widths], exitOpacity };
    };
  });
  return async () => {
    const result = await sample.evaluate((stop) => stop());
    await sample.dispose();
    return result;
  };
}

const shelf = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const offsets = (page: Page) => shelf(page, 'Watched').evaluate((watched) => {
  const column = watched.parentElement!;
  return [column.scrollTop, ...Array.from(column.querySelectorAll('.overflow-x-auto'), (pane) => pane.scrollLeft)];
});

async function library(page: Page, request: APIRequestContext) {
  await sift(request, {
    started0001: { level: 70, position: 10, position_at: 1766700400 },
    ...Object.fromEntries(Array.from({ length: 11 }, (_, index) => [
      `forest${String(index).padStart(5, '0')}`, { level: 80, saved: 1, watched: 1766700000 + index },
    ])),
  });
  await page.goto('/sift?view=library');
  const watched = shelf(page, 'Watched').getByTestId('video-card').nth(6);
  await shelf(page, 'Saved').getByTestId('video-card').nth(5).scrollIntoViewIfNeeded();
  await watched.scrollIntoViewIfNeeded();
  await expect(watched).toBeInViewport();
  const name = await watched.getByRole('link').first().innerText();
  await expect(shelf(page, 'Saved').getByRole('link', { name, exact: true })).toHaveCount(1);
  await watched.locator('.aspect-video img').evaluate((image: HTMLImageElement) => image.decode());
  return shelf(page, 'Watched').getByRole('link', { name, exact: true });
}

for (const reducedMotion of ['no-preference', 'reduce'] as const) {
  test(`Back restores the exact shelf, scroll position and focus with motion set to ${reducedMotion}`, async ({ page, request }) => {
    await page.emulateMedia({ reducedMotion });
    const link = await library(page, request);
    const before = await offsets(page);
    expect(before.filter((value) => value > 0)).toHaveLength(3);
    const read = await observe(page);
    await link.click();
    await playing(page);
    await expect(page.locator('canvas')).toHaveCount(0);
    await page.goBack();
    await expect(link).toBeVisible();
    await expect(page.locator('canvas')).toHaveCount(0);
    const { effects } = await read();
    expect.soft(await offsets(page)).toEqual(before);
    await expect.soft(link).toBeFocused();
    if (reducedMotion === 'reduce') expect(effects).toEqual([]);
    else expect(effects.filter((id) => id !== 'atelier-video-ready')).toEqual(['atelier-open-video', 'atelier-return-video']);
  });
}

test('opening panels and switching Theater resizes the same playing video', async ({ page, request }) => {
  await sift(request, { playing0001: { level: 80 }, another0001: { level: 75 } });
  await watch(page, 'playing0001');
  const original = await page.locator('video').elementHandle();
  const resize = async (name: string, press: () => Promise<void>) => {
    const read = await observe(page);
    await press();
    await page.evaluate(async () => {
      const effects = document.getAnimations().filter((animation) => animation.id === 'atelier-player-layout');
      await Promise.allSettled(effects.map((animation) => animation.finished));
    });
    await playing(page);
    expect(await original.evaluate((node) => node.isConnected && node === document.querySelector('video'))).toBe(true);
    const { widths, exitOpacity } = await read();
    if (name.startsWith('closing')) expect.soft(exitOpacity, name).toEqual([0]);
    expect.soft(widths.length, `intermediate video widths during ${name}`).toBeGreaterThan(2);
  };
  for (const name of ['Transcript', 'Chat']) {
    const panel = page.getByRole('complementary', { name });
    await resize(name, () => button(page, name).click());
    await expect(panel).toBeVisible();
    await resize(`closing ${name}`, () => button(panel, 'Close').click());
    await expect(button(page, name)).toBeFocused();
  }
  for (const state of ['true', 'false']) {
    await player(page).hover();
    const toggle = button(player(page), 'Theater');
    await resize('Theater', () => toggle.click());
    await expect(toggle).toHaveAttribute('aria-pressed', state);
  }
  const row = shelf(page, 'Up next').getByTestId('video-card').first();
  await row.scrollIntoViewIfNeeded();
  await row.locator('.aspect-video img').evaluate((image: HTMLImageElement) => image.decode());
  const next = row.getByRole('link').first();
  const title = await next.innerText();
  const read = await observe(page);
  await next.click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);
  await playing(page);
  expect((await read()).effects).toContain('atelier-open-video');
});

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test('Back minimizes the original playing video without a second thumbnail transition', async ({ page, request }) => {
    const link = await library(page, request);
    await link.tap();
    await playing(page);
    const video = await page.locator('video').elementHandle();
    const read = await observe(page);
    await page.goBack();
    await expect(page.getByRole('group', { name: 'Mini player' })).toBeInViewport();
    await playing(page);
    await expect(page.locator('video')).toHaveCount(1);
    expect(await video.evaluate((node) => node.isConnected)).toBe(true);
    expect((await read()).effects).not.toContain('atelier-return-video');
  });
});

test('a slow or failed request keeps the thumbnail only until the player can show the error', async ({ page, request }) => {
  const link = await library(page, request);
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  await page.route(/\/api\/sift\/videos\/[^/?]+$/, async (route) => {
    await gate;
    await route.fulfill({ status: 503, json: { error: 'Unavailable' } });
  });
  await link.click();
  const held = player(page).locator('canvas[aria-hidden=true]');
  try {
    await expect(held).toBeVisible();
    expect(await held.evaluate((node) => getComputedStyle(node).pointerEvents)).toBe('none');
  } finally {
    release();
  }
  await expect(page.getByText('Couldn’t load this video.')).toBeVisible();
  await expect(page.locator('canvas')).toHaveCount(0);
  await page.goBack();
  await expect(link).toBeFocused();
});

test('keyboard navigation restores the original card without moving a thumbnail', async ({ page, request }) => {
  const link = await library(page, request);
  const read = await observe(page);
  await link.press('Enter');
  await playing(page);
  await page.goBack();
  await expect(link).toBeFocused();
  expect((await read()).effects).toEqual([]);
});

test('Back before the player mounts discards the pending frame and restores the shelf', async ({ page, request }) => {
  const link = await library(page, request);
  const before = await offsets(page);
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  // Delay the lazy player code without depending on a generated chunk name.
  await page.route('**/_next/static/chunks/*.js*', async (route) => {
    await gate;
    await route.continue();
  });
  try {
    await link.click();
    await expect(page).toHaveURL(/\/sift\/video\?/);
    await expect(player(page)).toHaveCount(0);
    await page.goBack();
    await expect(link).toBeVisible();
    expect(await offsets(page)).toEqual(before);
    await expect(link).toBeFocused();
    expect(await page.locator('canvas').count()).toBe(0);
  } finally {
    release();
  }
});

test('the return animation targets a card after the long list restores its scroll', async ({ page, request }) => {
  await sift(request, Object.fromEntries(Array.from({ length: 60 }, (_, i) => [
    `grid${String(i).padStart(7, '0')}`, { title: `Film ${i}`, level: 80 },
  ])));
  await page.goto('/sift?view=all');
  const cards = page.getByTestId('video-card');
  await expect(cards.first()).toBeVisible();
  await page.mouse.move(640, 440);
  await page.mouse.wheel(0, 1750);
  await expect(cards.first()).not.toBeInViewport();
  const target = cards.nth(Math.floor((await cards.count()) / 2));
  await target.scrollIntoViewIfNeeded();
  const id = await target.getAttribute('data-video-id');
  const link = page.locator(`[data-video-id="${id}"]`).getByRole('link').first();
  await link.click();
  await playing(page);
  const read = await observe(page);
  await page.goBack();
  await expect(link).toBeFocused();
  await expect(link).toBeInViewport();
  await expect(page.locator('canvas')).toHaveCount(0);
  expect((await read()).effects).toContain('atelier-return-video');
});
