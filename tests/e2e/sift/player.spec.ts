/** Sift's player, in Chrome and Firefox: scripts/sift-e2e.sh player */
import { join } from 'node:path';

import { restartInstance } from '../restart';
import { alert, analysis, asked, at, button, evidence, expect, hold, player, playing, sift, SHOT, test, time, watch, world } from './helpers';

const slider = (page: Parameters<typeof player>[0], name: string) => player(page).getByRole('slider', { name });

/// given: a scored video that was watched up to 12 seconds
/// when: its page is opened, played for a while and opened again
/// then: it starts by itself at 12 seconds, and the second time where it was left; near its end it is marked as watched
test('a video continues where it was left', async ({ page, request }) => {
  const api = await sift(request, { resume0001: { level: 70, position: 12, position_at: 1766700600 } });
  await watch(page, 'resume0001');
  expect(await time(page)).toBeGreaterThan(11);
  await expect.poll(() => time(page)).toBeGreaterThan(16);
  await page.goto('/sift');
  await expect.poll(async () => (await api.get('videos/yt:resume0001')).position).toBeGreaterThan(15);
  await watch(page, 'resume0001');
  expect(await time(page)).toBeGreaterThan(14);
  await slider(page, 'Seek').press('9');
  await expect.poll(async () => Boolean((await api.get('videos/yt:resume0001')).watched), { timeout: 15_000 }).toBe(true);
});

/// given: a 4-minute video that plays from the start
/// when: the user selects a place near the end that is not loaded
/// then: playback continues from that place within 3 seconds
test('seeking to a place that is not loaded plays from there', async ({ page, request }) => {
  test.setTimeout(120_000);
  await sift(request, { seeking001: { level: 70, duration: 240 } });
  await watch(page, 'seeking001');
  expect(await page.evaluate(() => { const { buffered } = document.querySelector('video')!; return buffered.end(buffered.length - 1); }), 'loaded so far').toBeLessThan(200);
  const bar = await slider(page, 'Seek').boundingBox();
  const begun = Date.now();
  await page.mouse.click(bar!.x + bar!.width * (210 / 240), bar!.y + bar!.height / 2);
  await expect.poll(() => time(page), { timeout: 10_000, intervals: [50] }).toBeGreaterThan(208.5);
  await playing(page);
  expect(Date.now() - begun).toBeLessThan(3000);
  expect(await time(page)).toBeLessThan(216);
});

/// given: a 4-minute video at four times the speed, without skip segments
/// when: it plays to its end
/// then: the position never jumps over any part and never goes back
test('playback never jumps', async ({ page, request }) => {
  test.setTimeout(150_000);
  await sift(request, { through001: { level: 70, duration: 240 } });
  await watch(page, 'through001');
  await page.evaluate(() => {
    const video = document.querySelector('video')!;
    video.playbackRate = 4;
    const jumps: string[] = [];
    let [last, when] = [video.currentTime, performance.now()];
    const look = () => {
      const [now, clock] = [video.currentTime, performance.now()];
      if (now < last - 0.05 || now - last > ((clock - when) / 1000) * 4 + 0.35) jumps.push(`${last.toFixed(2)} → ${now.toFixed(2)}`);
      [last, when] = [now, clock];
      if (!video.ended) setTimeout(look, 50);
    };
    look();
    Object.assign(window, { jumps });
  });
  await expect.poll(() => time(page), { timeout: 110_000, intervals: [1000] }).toBeGreaterThan(236);
  expect(await page.evaluate(() => (window as unknown as { jumps: string[] }).jumps)).toEqual([]);
});

/// given: a video in two parts, the first with 12.3 seconds of media in the 13 seconds that its site states
/// when: playback at normal or double speed goes from the first part to the second
/// then: only the time without media is left out, not the last words before it
[1, 2].forEach((speed) => test(`the end of a part is played at speed ${speed}`, async ({ page, request }) => {
  await sift(request, { BV1edges0001: { platform: 'bilibili', level: 70, duration: 33, creator: 'bl:77' } }, { videos: { BV1edges0001: { parts: [12.3, 20] } } });
  await page.goto('/sift/video?id=bl:BV1edges0001&t=6');
  await playing(page);
  await page.evaluate((speed) => {
    const video = document.querySelector('video')!;
    video.playbackRate = speed;
    const skipped: number[] = [];
    let [last, when] = [video.currentTime, performance.now()];
    const look = () => {
      const [now, clock] = [video.currentTime, performance.now()];
      const more = now - last - ((clock - when) / 1000) * speed;
      if (more > 0.3) skipped.push(more);
      [last, when] = [now, clock];
      setTimeout(look, 10);
    };
    look();
    Object.assign(window, { skipped });
  }, speed);
  await expect.poll(() => time(page), { timeout: 15_000 }).toBeGreaterThan(15);
  const skipped = await page.evaluate(() => (window as unknown as { skipped: number[] }).skipped);
  expect(skipped).toHaveLength(1);
  expect(skipped[0]).toBeLessThan(0.7 + 0.15 * speed);
}));

/// given: a playing 4-minute video whose links expire
/// when: playback reaches a part that is not loaded yet
/// then: the server gets new links and playback goes on without an error message
test('an expired link is replaced without a stop', async ({ page, request }) => {
  test.setTimeout(120_000);
  await sift(request, { expired001: { level: 70, duration: 240 } });
  await watch(page, 'expired001');
  const lookups = (await asked({ kind: 'yt-dlp', what: 'lookup', id: 'expired001' })).length;
  await world({ expired: { expired001: lookups } });
  await slider(page, 'Seek').press('5');
  await at(page, 120, 4);
  await playing(page);
  await expect(alert(page)).toHaveCount(0);
  expect((await asked({ kind: 'yt-dlp', what: 'lookup', id: 'expired001' })).length).toBeGreaterThan(lookups);
});

/// given: a playing 4-minute video
/// when: Atelier's server stops and starts again
/// then: the loaded part goes on playing, no error is shown, and the next parts load once the server answers
test('playback survives a restart of the server', async ({ page, request }) => {
  test.setTimeout(150_000);
  await sift(request, { restart001: { level: 70, duration: 240 } });
  await watch(page, 'restart001');
  const run = process.env.WORKBENCH_E2E_RUN!;
  const before = await time(page);
  const began = Date.now();
  await restartInstance({
    binary: process.env.ATELIER_BINARY!, serverPort: Number(process.env.BEADS_WEB_PORT), sidecarPort: Number(process.env.BEADS_WORKBENCH_PORT),
    env: process.env, healthUrl: `${process.env.BEADS_E2E_URL}/api/health`, logFile: join(run, 'server.log'),
  });
  const moved = (await time(page)) - before;
  expect(moved, 'it played during the whole restart').toBeGreaterThan((Date.now() - began) / 1000 - 0.5);
  await at(page, before + 3, 1);
  await slider(page, 'Seek').press('8');
  await at(page, 192, 4);
  await playing(page);
  await expect(alert(page)).toHaveCount(0);
});

/// given: a playing video
/// when: the server reports another version, as after an update
/// then: the page keeps playing without a reload and offers Reload; a page of Atelier without a video reloads as before
test('an update waits while a video page is open', async ({ page, request }) => {
  await sift(request, { update0001: { level: 70 } });
  let version = 'first';
  let named = 0;
  await page.routeWebSocket(/\/api\//, (socket) => {
    const server = socket.connectToServer();
    server.onMessage((message) => {
      const frame = typeof message === 'string' ? JSON.parse(message) as { tag: string } : null;
      if (frame?.tag === 'server') named += 1;
      socket.send(frame?.tag === 'server' ? JSON.stringify({ tag: 'server', data: JSON.stringify({ version }) }) : message);
    });
    socket.onMessage((message) => server.send(message));
    sockets.push(() => socket.close());
  });
  const sockets: (() => void)[] = [];
  const mark = () => page.evaluate(() => { (window as unknown as { mark: number }).mark = 1; });
  const marked = () => page.evaluate(() => (window as unknown as { mark?: number }).mark ?? 0);
  await watch(page, 'update0001');
  await mark();
  version = 'second';
  sockets.splice(0).forEach((close) => close());
  await expect(button(page, 'Reload')).toBeVisible({ timeout: 20_000 });
  await playing(page);
  const desktop = page.viewportSize()!;
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId('sift-bar').and(page.locator(':visible'))).toHaveCount(0);
  await expect(button(page, 'Reload'), 'a phone offers it too').toBeInViewport();
  await page.setViewportSize(desktop);
  expect(await marked(), 'the video page was not reloaded').toBe(1);
  named = 0;
  await page.goto('/sift?view=all');
  await expect.poll(() => named, 'the page heard the second version').toBeGreaterThan(0);
  await mark();
  version = 'third';
  sockets.splice(0).forEach((close) => close());
  await expect.poll(marked, { timeout: 20_000 }).toBe(0);
});

/// given: a video with a sponsor segment from 5 to 12 seconds
/// when: playback reaches it
/// then: it is skipped with a note, and Undo plays it
test('a skip segment is skipped and can be undone', async ({ page, request }) => {
  await sift(request, { sponsor001: { level: 70 } }, { segments: { sponsor001: [['sponsor', 5, 12]] } });
  await watch(page, 'sponsor001');
  const undo = button(player(page), 'Undo');
  await expect(undo).toBeVisible({ timeout: 15_000 });
  expect(await time(page)).toBeGreaterThan(11.5);
  await undo.click();
  await expect.poll(() => time(page)).toBeLessThan(9);
  await playing(page);
  await expect.poll(() => time(page), { timeout: 10_000 }).toBeGreaterThan(8);
  expect(await time(page), 'the segment plays after Undo').toBeLessThan(11.5);
});

/// given: a playing video in three qualities with captions
/// when: speed, quality, captions, volume and mute are chosen in the controls, and the page is opened again
/// then: each takes effect, and speed, volume and captions are kept
test('speed, quality, captions and volume can be chosen', async ({ page, request }) => {
  await sift(request, { choices001: { level: 70 } });
  await watch(page, 'choices001');
  const video = <T,>(read: (one: HTMLVideoElement) => T) => page.evaluate(`(${read.toString()})(document.querySelector('video'))`) as Promise<T>;
  const choose = async (menu: string, name: string) => { await button(player(page), menu).click(); await page.getByRole('menuitemradio', { name, exact: true }).click(); };
  await choose('Speed', '1.5');
  expect(await video((one) => [one.playbackRate, one.preservesPitch].join())).toBe('1.5,true');
  await choose('Quality', '144p');
  await expect.poll(() => video((one) => one.videoHeight), { timeout: 15_000 }).toBe(144);
  await choose('Quality', 'Auto');
  await button(player(page), 'Captions').click();
  await slider(page, 'Seek').press('Home');
  await expect(player(page).getByText('Prices rose in the spring.')).toBeVisible();
  await button(player(page), 'Mute').click();
  expect(await video((one) => one.muted || one.volume === 0)).toBe(true);
  await button(player(page), 'Unmute').click();
  await slider(page, 'Volume').press('Home');
  await slider(page, 'Volume').press('ArrowRight');
  const volume = await video((one) => one.volume);
  expect(volume).toBeGreaterThan(0);
  expect(volume).toBeLessThan(0.3);
  await watch(page, 'choices001');
  expect(await video((one) => [one.playbackRate, one.volume].join())).toBe(`1.5,${volume}`);
  await expect(button(player(page), 'Captions')).toHaveAttribute('aria-pressed', 'true');
});

/// given: a foreign video that is translated
/// when: it is opened, and the original sound and captions are chosen
/// then: English captions and English audio are used first, and one control changes to the original
test('a foreign video has English captions and audio', async ({ page, request }) => {
  test.setTimeout(90_000);
  await sift(request, { foreign001: { level: 70, language: 'zh', title_en: 'Prices rise', subtitle_status: 'done', transcript: '[[0,4,"春天价格上涨了。"],[4,9,"然后又下降了。"]]', subtitles: '[[0,4,"Prices rose in the spring."],[4,9,"Then they fell again."]]' } },
    { videos: { foreign001: { language: 'zh', captions: { zh: [[0, 4, '春天价格上涨了。'], [4, 9, '然后又下降了。']] } } } });
  await watch(page, 'foreign001');
  await expect(player(page).getByText('Prices rose in the spring.')).toBeVisible();
  const audio = button(player(page), 'Audio');
  await audio.click();
  await expect(page.getByRole('menuitemradio', { name: 'English' })).toBeChecked();
  await page.getByRole('menuitemradio', { name: 'Original' }).click();
  await playing(page);
  await expect(alert(page)).toHaveCount(0);
  await audio.click();
  await expect(page.getByRole('menuitemradio', { name: 'Original' })).toBeChecked();
});

/// given: a foreign video without a translation, and an account at its usage limit
/// when: it is opened
/// then: the page says that the translation waits, not that it goes on, and no caption promises one
test('a translation that cannot start says that it waits', async ({ page, request }) => {
  const lines = [[0, 14, '春天价格上涨了。'], [14, 29, '然后又下降了。']];
  await sift(request, { waiting001: { level: 70, language: 'zh', title_en: 'Prices rise', subtitle_status: 'wanted', transcript: JSON.stringify(lines) } },
    { aiFails: { translate: ['limit'] }, videos: { waiting001: { language: 'zh', captions: { zh: lines } } } });
  await watch(page, 'waiting001');
  await expect(page.getByText('Waiting to translate from Chinese')).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(/reached its usage limit/)).toBeVisible();
  await playing(page);
  await expect(page.getByText(/Translating/)).toHaveCount(0);
});

/// given: a held 30-second video with two sections
/// when: the shortcuts of the old app are pressed
/// then: each does what it did there, and ? lists them
test('the keyboard controls the player', async ({ page, request }) => {
  await sift(request, { keyboard01: { level: 70 } });
  await watch(page, 'keyboard01');
  await page.keyboard.press('k');
  await expect(button(player(page), 'Play')).toBeVisible();
  for (const [key, seconds] of [['5', 15], ['j', 5], ['l', 15], ['ArrowLeft', 10], ['ArrowRight', 15], ['Shift+ArrowLeft', 9], ['Shift+ArrowLeft', 0], ['Shift+ArrowRight', 9], ['Home', 0], ['2', 6]] as const) {
    await page.keyboard.press(key);
    await at(page, seconds, 0.6);
  }
  const rate = () => page.evaluate(() => document.querySelector('video')!.playbackRate);
  await page.keyboard.press('Shift+>');
  await expect.poll(rate).toBe(1.25);
  await page.keyboard.press('Shift+<');
  await expect.poll(rate).toBe(1);
  await page.keyboard.press('m');
  await expect(button(player(page), 'Unmute')).toBeVisible();
  await page.keyboard.press('c');
  await expect(button(player(page), 'Captions')).toHaveAttribute('aria-pressed', 'true');
  const width = async () => (await player(page).boundingBox())!.width;
  const usual = await width();
  await page.keyboard.press('t');
  await expect(button(player(page), 'Theater')).toHaveAttribute('aria-pressed', 'true');
  expect(await width()).toBeGreaterThanOrEqual(usual);
  await page.keyboard.press('f');
  // A headless Firefox has a screen of its own size.
  await expect.poll(async () => (await player(page).boundingBox())!.height - await page.evaluate(() => window.innerHeight)).toBe(0);
  expect(await page.evaluate(() => window.innerHeight)).toBeGreaterThan(700);
  await page.keyboard.press('f');
  await expect.poll(async () => (await player(page).boundingBox())!.height - await page.evaluate(() => window.innerHeight)).toBeLessThan(0);
  await page.keyboard.press('Space');
  await playing(page);
  await page.keyboard.press('?');
  await expect(page.getByRole('dialog', { name: 'Keyboard shortcuts' })).toContainText('Theater');
  await expect(page.getByRole('dialog', { name: 'Keyboard shortcuts' })).toContainText('Search/');
});

/// given: a held video with two sections
/// when: the seek bar is focused, moved with the arrow keys, and pointed at
/// then: its value is a time that a screen reader can read, the label names the time and section, and the current section stands beside the time
test('the seek bar names the time and the section', async ({ page, request }) => {
  await sift(request, { seekbar001: { level: 70 } });
  await watch(page, 'seekbar001');
  await hold(page);
  const bar = slider(page, 'Seek');
  await bar.focus();
  await bar.press('Home');
  await bar.press('ArrowRight');
  await expect(bar).toHaveAttribute('aria-valuetext', /^0:05 of 0:30/);
  await expect(player(page).getByText('The rise')).toBeVisible();
  const box = (await bar.boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height / 2);
  await expect(player(page).getByRole('tooltip')).toContainText(/0:1[45].*The fall/);
  await page.screenshot({ path: SHOT('player') });
});

/// given: a video with a claim that is made after 6 seconds, checked on the web
/// when: the video plays to it, the claim is opened, closed and made again, and claims are turned off
/// then: a box in the corner shows the claim and its verdict when it is made, stays while it is open, goes away when it is closed, and does not come back once claims are off, also after a reload; the seek bar marks the claim
test('a claim is shown when it is made', async ({ page, request }) => {
  test.setTimeout(60_000);
  const claim = { claim: 'Prices rose in spring', at: 6, kind: 'fact', support: 'partial', note: 'Shown', check: { verdict: 'false', finding: 'The report says they fell', links: [evidence('Report', { shows: 'contradicts' })] } };
  await sift(request, { claiming01: { analysis: analysis(70, { claims: [claim] }), duration: 60 } });
  await watch(page, 'claiming01');
  const box = page.getByRole('complementary', { name: 'Claim', exact: true });
  await expect(box).toBeHidden();
  await expect(box).toBeVisible({ timeout: 15_000 });
  expect(await time(page)).toBeGreaterThanOrEqual(5.9);
  expect(await time(page)).toBeLessThan(8);
  await expect(box).toContainText(/False.*Prices rose in spring/s);
  await page.screenshot({ path: SHOT('claim-box') });
  await button(box, /Prices rose in spring/).click();
  await expect(box).toContainText('The report says they fell');
  await expect(box.getByRole('link', { name: 'Report' })).toHaveAttribute('href', 'https://example.com/found');
  await expect.poll(() => time(page), { timeout: 25_000, message: 'the claim is long over' }).toBeGreaterThan(20);
  await expect(box).toBeVisible();
  await button(box, 'Close claim').click();
  await expect(box).toBeHidden();
  await hold(page);

  const bar = (await slider(page, 'Seek').boundingBox())!;
  const mark = (await page.getByTestId('seek-point').boundingBox())!;
  expect(Math.abs(mark.x + mark.width / 2 - (bar.x + bar.width * 0.1)), 'the mark is where the claim is made').toBeLessThan(bar.width * 0.02);
  await page.mouse.move(mark.x + mark.width / 2, mark.y + mark.height / 2);
  await expect(player(page).getByText(/False: Prices rose in spring/)).toBeVisible();
  await page.mouse.click(mark.x + mark.width / 2, mark.y + mark.height / 2);
  await page.mouse.move(5, 5);
  if ((await time(page)) < 6) await page.keyboard.press('ArrowRight');
  await expect(box).toBeVisible();
  await button(player(page), 'Claims').click();
  await expect(box).toBeHidden();
  await page.goto('/sift/video?id=yt:claiming01&t=7');
  await playing(page);
  await expect(button(player(page), 'Claims')).toHaveAttribute('aria-pressed', 'false');
  await expect(box).toBeHidden();
  await button(player(page), 'Claims').click();
  await expect(box).toBeVisible();
});

/// given: a video whose lookups YouTube refuses
/// when: its page is opened
/// then: the page says so with the next attempt, offers Retry and a link at the same time, plays YouTube's own player in a frame, and loads no YouTube script into the page; Retry works when YouTube answers again
test('a refused video says why and has a fallback', async ({ page, request }) => {
  test.setTimeout(120_000);
  await sift(request, { refused001: { level: 70 } }, { refuse: ['*'] });
  const scripts: string[] = [];
  page.on('request', (one) => { if (one.resourceType() === 'script' && one.frame() === page.mainFrame()) scripts.push(one.url()); });
  await page.route(/youtube(-nocookie)?\.com/, (route) => route.fulfill({ contentType: 'text/html', body: 'YouTube' }));
  await page.goto('/sift/video?id=yt:refused001');
  await expect(player(page)).toContainText(/YouTube is refusing requests/, { timeout: 60_000 });
  await expect(player(page).getByRole('link', { name: 'Open on YouTube' })).toBeVisible();
  await expect(player(page).locator('iframe[src*="youtube"]')).toHaveCount(1);
  expect(scripts.filter((one) => !one.startsWith(process.env.BEADS_E2E_URL!))).toEqual([]);
  await world({ refuse: [] });
  await button(player(page), 'Retry').click();
  await playing(page);
});

/// given: a RuTube video of 4 minutes with a key frame every 5 seconds, in pieces of their own whose numbers have gaps
/// when: it is opened, its position is changed, and another quality is chosen
/// then: it plays from its start, from the new position, and in that quality, with nothing left out between pieces
test('a RuTube video plays, seeks and changes its quality', async ({ page, request }) => {
  test.setTimeout(120_000);
  const id = 'ab000000000000000000000000000001';
  const api = await sift(request, {}, { search: { '*': [] }, rutube: { results: [{ id, title: 'Цены выросли', duration: 240 }], captions: { [id]: { ru: [[0, 200, 'Весной цены выросли.']] } } } });
  await api.post('topics', { name: 'Economy', notes: '' });
  await expect.poll(async () => (await request.get(`/api/sift/videos/rt:${id}`)).status(), { timeout: 20_000 }).toBe(200);
  // The outside world makes its files at the first request, which takes long.
  expect((await request.get(`/api/sift/videos/rt:${id}/manifest`, { timeout: 60_000 })).ok()).toBe(true);
  await page.goto(`/sift/video?id=rt:${id}`);
  await playing(page);
  expect(await time(page)).toBeLessThan(5);
  await page.evaluate(() => {
    const video = document.querySelector('video')!;
    const stops: number[] = [];
    video.addEventListener('waiting', () => stops.push(video.currentTime));
    Object.assign(window, { stops });
  });
  // Over the ends of two pieces.
  await expect.poll(() => time(page), { timeout: 20_000 }).toBeGreaterThan(11);
  expect(await page.evaluate(() => (window as unknown as { stops: number[] }).stops), 'playback stopped at').toEqual([]);
  expect(await page.evaluate(() => { const { buffered } = document.querySelector('video')!; return buffered.length; }), 'parts that are loaded').toBe(1);
  const bar = await slider(page, 'Seek').boundingBox();
  await page.mouse.click(bar!.x + bar!.width * (182.5 / 240), bar!.y + bar!.height / 2);
  await at(page, 184, 3);
  await playing(page);
  await button(player(page), 'Quality').click();
  await expect(page.getByRole('menuitemradio')).toHaveText([/^Auto/, '1080p', '720p', '480p', '144p']);
  await page.getByRole('menuitemradio', { name: '480p' }).click();
  await expect.poll(() => page.evaluate(() => document.querySelector('video')!.videoHeight), { timeout: 15_000 }).toBe(476);
  await playing(page);
  await expect(alert(page)).toHaveCount(0);
  await expect(page.getByRole('link', { name: /RuTube/ })).toHaveAttribute('href', new RegExp(`^https://rutube\\.ru/video/${id}/`));
});
