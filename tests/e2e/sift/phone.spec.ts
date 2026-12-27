/** Sift on a phone: scripts/sift-e2e.sh phone */
import { at, button, card, cards, expect, fits, hold, player, playing, sift, SHOT, test, time, watch } from './helpers';

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

/// given: videos, a topic and a chosen AI
/// when: every page of Sift, its settings, the enabling dialog and the video page with each panel are opened on a phone, on a tablet and on a wide screen, in the dark and the light theme
/// then: nothing is cut off and no page scrolls sideways
for (const [name, width, height, theme] of [['phone', 390, 844, 'default'], ['phone-light', 390, 844, 'github-clean'], ['tablet', 820, 1180, 'default'], ['wide', 1920, 1080, 'default']] as const) {
  test(`every page fits the screen: ${name}`, async ({ page, request }) => {
    test.setTimeout(60_000);
    await sift(request, { fitting001: { level: 80, title: 'A very long title about the prices of bread in all the villages of the region, part twelve' }, fitting002: { level: 60 }, fitting003: { level: 50, saved: 1 } });
    const pages = ['/sift', '/sift?view=all', '/sift?view=library', '/sift?view=creators', '/sift?view=topics', '/settings?section=sift', '/sift/video?id=yt:fitting001', '/sift/video?id=yt:fitting001&panel=chat', '/sift/video?id=yt:fitting001&panel=transcript'];
    await page.setViewportSize({ width, height });
    await page.goto('/sift');
    await page.evaluate((chosen) => localStorage.setItem('beads-theme', chosen), theme);
    for (const address of pages) {
      await page.goto(address);
      await page.waitForLoadState('networkidle').catch(() => undefined);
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
  await page.getByText('Shows each step').scrollIntoViewIfNeeded();
  await expect(player(page)).toBeInViewport({ ratio: 0.9 });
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
  const loaded: string[] = [];
  page.on('request', (one) => { if (one.url().includes('/media/')) loaded.push(one.url()); });
  await button(page, 'Listen').click();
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
