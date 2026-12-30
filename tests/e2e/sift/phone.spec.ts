/** Sift on a phone: scripts/sift-e2e.sh phone */
import { analysis, at, button, card, cards, evidence, expect, fits, hold, player, playing, shows, sift, SHOT, test, time, watch } from './helpers';

import type { Page } from '@playwright/test';


test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

/// given: videos, a topic and a chosen AI
/// when: every page of Sift, its settings, the enabling dialog and the video page with each panel are opened on a phone, on a tablet and on a wide screen, in the dark and the light theme
/// then: nothing is cut off and no page scrolls sideways
for (const [name, width, height, theme] of [['phone', 390, 844, 'default'], ['phone-light', 390, 844, 'github-clean'], ['tablet', 820, 1180, 'default'], ['wide', 1920, 1080, 'default']] as const) {
  test(`every page fits the screen: ${name}`, async ({ page, request }) => {
    test.setTimeout(60_000);
    const claims = [{ claim: 'Bread in the villages of the region costs three times as much as it did ten years ago', at: 0, kind: 'fact', support: 'partial', note: 'Shown', check: { verdict: 'partly', finding: 'The report gives a lower number', links: [
      evidence('The prices of bread in the villages of the region: a survey in twelve parts', { shows: 'partly', basis: 'The statistics office of the region asked 4,000 households in 212 villages, every month from 2015 to 2025' }),
      evidence('Bread prices triple', { url: 'https://example.com/news', type: 'report', basis: '' }),
    ] } }, { claim: 'Prices will fall again next year', at: 9, kind: 'prediction', support: 'none', note: 'Only stated' }];
    const sources = [
      { name: 'Statistics office of the region, survey of prices in the villages', type: 'document_or_data', used_for: 'facts', interest: 'Owned by the government of the region', note: 'The prices of ten years' },
      { name: 'Evening newspaper', type: 'news', origin: 'Statistics office, survey of prices, 2025', used_for: 'both', interest: 'Owned by a publisher', note: 'The headline figure' },
      { name: 'An economist', type: 'independent_expert', used_for: 'analysis', interest: '', note: 'Expects lower prices' },
    ];
    await sift(request, { fitting001: { analysis: analysis(80, { claims, source_list: sources }), title: 'A very long title about the prices of bread in all the villages of the region, part twelve' }, fitting002: { level: 60 }, fitting003: { level: 50, saved: 1 } });
    const pages = ['/sift', '/sift?view=all', '/sift?view=library', '/sift?view=creators', '/sift?view=topics', '/settings?section=sift', '/settings?section=sift&tab=accounts', '/settings?section=sift&tab=ai', '/settings?section=sift&tab=points', '/sift/video?id=yt:fitting001', '/sift/video?id=yt:fitting001&tab=claims', '/sift/video?id=yt:fitting001&tab=sources', '/sift/video?id=yt:fitting001&tab=score', '/sift/video?id=yt:fitting001&panel=chat', '/sift/video?id=yt:fitting001&panel=transcript'];
    await page.setViewportSize({ width, height });
    await page.goto('/sift');
    await page.evaluate((chosen) => localStorage.setItem('beads-theme', chosen), theme);
    for (const address of pages) {
      await page.goto(address);
      await page.waitForLoadState('networkidle').catch(() => undefined);
      const closed = page.getByRole('tabpanel').locator('li button[aria-expanded=false]');
      // An open panel lies over them on a phone.
      if (!address.includes('panel=') && (await closed.count())) {
        while (await closed.count()) await closed.first().click();
        // The rows fade in, and the picture shows them as they stay.
        await page.waitForTimeout(250);
      }
      expect(await page.evaluate(() => document.documentElement.classList.contains('light')), name).toBe(name === 'phone-light');
      await fits(page, `${address} at ${width}`);
      await page.screenshot({ path: SHOT(`${name}-${address.replace(/\W+/g, '-').replace(/^-/, '')}`) });
    }
  });
}

/// given: Atelier on a phone
/// when: Sift is chosen in the menu, a video is opened, and its text, transcript and chat are scrolled or opened
/// then: the player stays at the top and visible, and the panel is below it
test('the player stays visible', async ({ page, request }) => {
  await sift(request, { staying001: { level: 80 } });
  await page.goto('/');
  await page.getByTestId('shell-menu').click();
  await page.getByTestId('shell-menu-sift').click();
  await card(page, 'Video staying001').getByRole('link').first().click();
  await playing(page);
  await button(page, 'Why this score').click();
  await expect(page.getByText('Shows each step')).toBeInViewport();
  await expect(player(page)).toBeInViewport({ ratio: 0.9 });
  const [shown, tabs] = [await player(page).boundingBox(), await page.getByRole('tablist').boundingBox()];
  expect(tabs!.y, 'the tabs are below the player').toBeGreaterThanOrEqual(shown!.y + shown!.height - 1);
  for (const name of ['Transcript', 'Chat']) {
    await button(page, name).click();
    const panel = page.getByRole('complementary', { name });
    await expect(panel).toBeVisible();
    const [video, below] = [await player(page).boundingBox(), await panel.boundingBox()];
    expect(video!.y, `${name}: the player is on the screen`).toBeGreaterThanOrEqual(0);
    expect(below!.y, `${name} is below the player`).toBeGreaterThanOrEqual(video!.y + video!.height - 1);
    await button(panel, 'Close').click();
  }
  await playing(page);
});

/// given: a video with a claim, on a phone
/// when: the claim is made, its box is opened, and claims are turned off in the menu
/// then: the box stays inside the image, also when it is open, and is gone once claims are off
test('a claim fits in the image', async ({ page, request }) => {
  const finding = 'The report gives a lower number for every village in the region, and for most of the towns as well. '.repeat(4);
  await sift(request, { claimed001: { analysis: analysis(80, { claims: [{ claim: 'Bread in the villages of the region costs three times as much as it did ten years ago', at: 0, kind: 'fact', support: 'partial', note: null, check: { verdict: 'partly', finding, links: [evidence('Report', { shows: 'partly' })] } }] }) } });
  await watch(page, 'claimed001');
  await hold(page);
  const box = page.getByRole('complementary', { name: 'Claim', exact: true });
  const inside = async (what: string) => {
    const [image, one] = [(await page.locator('video').boundingBox())!, (await box.boundingBox())!];
    expect([one.x >= image.x, one.y >= image.y, one.x + one.width <= image.x + image.width, one.y + one.height <= image.y + image.height], what).toEqual([true, true, true, true]);
  };
  await inside('closed');
  await button(box, /Bread in the villages/).tap();
  await expect(box.getByRole('link', { name: 'Report' })).toBeAttached();
  await page.waitForTimeout(300);
  await inside('open');
  await box.getByRole('link', { name: 'Report' }).scrollIntoViewIfNeeded();
  await expect(box.getByRole('link', { name: 'Report' })).toBeInViewport();
  await button(player(page), 'Playback settings').tap();
  await page.getByRole('menuitemcheckbox', { name: 'Show claims' }).tap();
  await expect(box).toBeHidden();
});

/// given: a playing video on a phone
/// when: Listen is pressed, and later Watch
/// then: only sound is loaded and it continues from the same position, the lock screen gets the title, creator, image, position and controls that work, and Watch returns to the same position
test('listening continues with the sound alone', async ({ page, request }) => {
  await page.addInitScript(() => {
    const handlers: Record<string, (given: object) => void> = {};
    const set = navigator.mediaSession.setActionHandler.bind(navigator.mediaSession);
    navigator.mediaSession.setActionHandler = (name, act) => { if (act) handlers[name] = act as (given: object) => void; set(name, act); };
    const place = navigator.mediaSession.setPositionState.bind(navigator.mediaSession);
    navigator.mediaSession.setPositionState = (state) => { Object.assign(window, { place: state }); place(state); };
    Object.assign(window, { handlers });
  });
  await sift(request, { listening1: { level: 80, title: 'Bread and work', channel: 'Good Shop', duration: 120 }, following1: { level: 70 } });
  await watch(page, 'listening1');
  await expect.poll(() => time(page)).toBeGreaterThan(4);
  const before = await time(page);
  await button(page, 'Listen').click();
  const loaded: string[] = [];
  page.on('request', (one) => { if (one.url().includes('/media/')) loaded.push(one.url()); });
  await expect.poll(() => page.evaluate(() => { const one = document.querySelector('audio'); return one !== null && !one.paused && one.currentTime > 0; }), { timeout: 15_000 }).toBe(true);
  expect(Math.abs((await time(page)) - before), 'the same position').toBeLessThan(6);
  expect(loaded.filter((one) => /\/(136|137|160)(\?|$)/.test(one)), 'video loaded while listening').toEqual([]);
  const session = await page.evaluate(() => {
    const { metadata } = navigator.mediaSession;
    const own = window as unknown as { handlers: object; place?: { duration: number } };
    return { title: metadata?.title, artist: metadata?.artist, images: metadata?.artwork.length ?? 0, controls: Object.keys(own.handlers), duration: Math.round(own.place?.duration ?? 0) };
  });
  expect(session).toMatchObject({ title: 'Bread and work', artist: 'Good Shop', duration: 120 });
  expect(session.images).toBeGreaterThan(0);
  expect(session.controls).toEqual(expect.arrayContaining(['play', 'pause', 'seekbackward', 'seekforward', 'seekto', 'nexttrack']));
  const press = (name: string, given: object = {}) => page.evaluate(([key, more]) => (window as unknown as { handlers: Record<string, (given: object) => void> }).handlers[key as string]({ action: key, ...(more as object) }), [name, given] as const);
  await press('seekto', { seekTime: 60 });
  await at(page, 60, 3);
  await press('pause');
  expect(await page.evaluate(() => document.querySelector('audio')!.paused)).toBe(true);
  await button(page, 'Watch').click();
  await expect(page.locator('video')).toBeVisible();
  await at(page, 60, 4);
});

/** Where on the image a finger goes: shares of its width and height. */
async function spot(page: Page, across: number, along: number) {
  const image = (await page.locator('video').boundingBox())!;
  return { x: image.x + image.width * across, y: image.y + image.height * along };
}

async function tap(page: Page, across: number, times = 1): Promise<void> {
  const { x, y } = await spot(page, across, 0.5);
  for (let one = 0; one < times; one += 1) await page.touchscreen.tap(x, y);
}

/** One finger that moves by `by` points up or down. `held` runs before it is lifted. */
async function slideBy(page: Page, across: number, by: number, held?: () => Promise<void>): Promise<void> {
  const touch = await page.context().newCDPSession(page);
  const { x, y } = await spot(page, across, 0.5);
  const send = (type: 'touchStart' | 'touchMove' | 'touchEnd', to: number) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x, y: to, id: 1 }] });
  await send('touchStart', y);
  for (let step = 1; step <= 12; step += 1) await send('touchMove', y + (by * step) / 12);
  await held?.();
  await send('touchEnd', y + by);
  await touch.detach();
}

const paused = (page: Page) => page.evaluate(() => document.querySelector('video')!.paused);

/// given: a playing video on a phone
/// when: one side of the image is tapped twice, tapped further, and then the other side; and a side and the middle are tapped once
/// then: it jumps 10 seconds for the first two taps and 10 more for each further one, back on the left and ahead on the right; a single tap shows or hides the button on the image; it keeps playing
test('two taps on a side jump', async ({ page, request }) => {
  await sift(request, { tapping001: { level: 80 } });
  await watch(page, 'tapping001');
  const jump = page.getByTestId('jump');
  const from = await time(page);
  await tap(page, 0.85, 2);
  await expect(jump).toHaveText('+10 s');
  await page.screenshot({ path: SHOT('phone-jump'), animations: 'disabled' });
  await tap(page, 0.85, 1);
  await expect(jump).toHaveText('+20 s');
  await at(page, from + 21, 2);
  await expect(jump).toBeHidden();
  expect(await paused(page), 'it keeps playing').toBe(false);
  const later = await time(page);
  await tap(page, 0.15, 2);
  await expect(jump).toHaveText('−10 s');
  await at(page, later - 9, 2);
  await expect(jump).toBeHidden();
  const minimise = button(player(page), 'Minimize');
  await expect.poll(() => shows(minimise), 'it goes away by itself').toBe(0);
  await tap(page, 0.15);
  await expect.poll(() => shows(minimise), 'one tap on a side shows it').toBe(1);
  await tap(page, 0.5);
  await expect.poll(() => shows(minimise), { message: 'one tap in the middle hides it', timeout: 1500 }).toBe(0);
  expect(await paused(page), 'a tap does not pause').toBe(false);
  await expect(jump).toBeHidden();
});

/// given: a playing video in full screen on a phone
/// when: a finger slides down and up on the right and on the left half, and two taps are made on a side, and the sound is slid to nothing
/// then: the right half changes the volume and the left half the brightness of the image, each with a bar of the same length and its value; nothing pauses; one tap shows the controls, with Unmute; outside full screen the image is as it was made
test('slides in full screen change volume and brightness', async ({ page, request }) => {
  await sift(request, { sliding001: { level: 80 } });
  await watch(page, 'sliding001');
  const level = page.getByTestId('level');
  const volume = () => page.evaluate(() => document.querySelector('video')!.volume);
  const light = () => page.evaluate(() => { for (let one: Element | null = document.querySelector('video'); one; one = one.parentElement) { const { filter } = getComputedStyle(one); if (filter !== 'none') return Number(/brightness\(([\d.]+)\)/.exec(filter)?.[1]); } return 1; });
  const bars: number[] = [];
  const measure = async (name: string, value: RegExp) => {
    const bar = level.getByRole('progressbar', { name });
    await expect(level).toHaveText(value);
    const [whole, filled] = [(await bar.boundingBox())!.width, (await bar.locator('> *').boundingBox())!.width];
    expect(Math.abs((filled / whole) * 100 - parseInt((await level.textContent())!)), `${name}: the bar shows the value beside it`).toBeLessThan(1);
    bars.push(whole);
  };

  await slideBy(page, 0.8, -60);
  expect(await volume(), 'outside full screen a slide leaves the volume').toBe(1);

  // A phone turns by itself when it enters full screen.
  await page.setViewportSize({ width: 844, height: 390 });
  // The browser leaves out the click of a tap within a tenth of a second of a slide.
  await page.waitForTimeout(300);
  await button(player(page), 'Full screen').tap();
  await expect(button(player(page), 'Exit full screen')).toBeAttached();
  await expect.poll(async () => (await page.locator('video').boundingBox())!.width).toBe(844);

  await slideBy(page, 0.8, 100, async () => {
    await measure('Volume', /^\d\d%$/);
    await page.screenshot({ path: SHOT('phone-volume'), animations: 'disabled' });
  });
  const quieter = await volume();
  expect(quieter).toBeLessThan(0.85);
  expect(quieter).toBeGreaterThan(0.4);
  expect(await light(), 'the right half leaves the brightness').toBe(1);
  await expect(level).toBeHidden();
  await slideBy(page, 0.8, -40);
  expect(await volume()).toBeGreaterThan(quieter);

  const louder = await volume();
  await slideBy(page, 0.2, 100, async () => {
    await measure('Brightness', /^[1-4]\d%$/);
    await page.screenshot({ path: SHOT('phone-brightness'), animations: 'disabled' });
  });
  const darker = await light();
  expect(darker).toBeLessThan(0.85);
  expect(await volume(), 'the left half leaves the volume').toBe(louder);
  await slideBy(page, 0.2, -170, () => measure('Brightness', /^([6-9]\d|100)%$/));
  expect(await light()).toBeGreaterThan(1);
  expect(new Set(bars).size, `the bars are equally long: ${bars.join()}`).toBe(1);
  expect(await paused(page), 'a slide is not a tap').toBe(false);

  const from = await time(page);
  await tap(page, 0.85, 2);
  await expect(page.getByTestId('jump')).toHaveText('+10 s');
  await at(page, from + 11, 2);

  for (let one = 0; one < 3; one += 1) await slideBy(page, 0.8, 150);
  expect(await volume(), 'the sound can be turned off').toBe(0);
  await expect(button(player(page), 'Unmute'), 'the controls go away by themselves').toBeHidden();
  await tap(page, 0.5);
  await button(player(page), 'Unmute').tap();
  expect(await volume()).toBeGreaterThan(0.3);
  await expect(button(player(page), 'Unmute')).toBeHidden();

  await page.evaluate(() => document.exitFullscreen());
  await expect(button(player(page), 'Full screen')).toBeAttached();
  expect(await light(), 'outside full screen the image is as it was made').toBe(1);
});

/// given: a phone and a touch screen
/// when: the player's controls and the cards are measured
/// then: every button can be pressed with a finger: at least 40 points in one direction and 32 in the other
test('controls are large enough for a finger', async ({ page, request }) => {
  await sift(request, { finger0001: { level: 80 }, finger0002: { level: 70 } });
  await page.goto('/sift');
  await expect(cards(page)).toHaveCount(2);
  await watch(page, 'finger0001');
  await hold(page);
  const small = await page.evaluate(() => [...document.querySelectorAll('[aria-label="Video player"] button, [aria-label="Video player"] [role=slider]')]
    .map((one) => ({ name: one.getAttribute('aria-label') ?? one.textContent, box: one.getBoundingClientRect() }))
    .filter(({ box }) => box.width > 0 && (Math.max(box.width, box.height) < 40 || Math.min(box.width, box.height) < 32)).map(({ name, box }) => `${name}: ${Math.round(box.width)} × ${Math.round(box.height)}`));
  expect(small).toEqual([]);
});
