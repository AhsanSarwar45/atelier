/** The transcript beside a video: scripts/sift-e2e.sh transcript */
import { at, button, expect, hold, player, sift, SHOT, test, watch } from './helpers';

const panel = (page: Parameters<typeof player>[0]) => page.getByRole('complementary', { name: 'Transcript' });
const line = (page: Parameters<typeof player>[0], text: string) => panel(page).getByRole('listitem').filter({ hasText: text });

/// given: a playing video with three lines
/// when: Transcript is opened, playback goes on, and a line is selected
/// then: the current line is marked and changes with playback, and selecting a line moves the video there
test('the transcript follows the video and moves it', async ({ page, request }) => {
  await sift(request, { follow0001: { level: 70 } });
  await watch(page, 'follow0001');
  await button(page, 'Transcript').click();
  await expect(line(page, 'Prices rose in the spring.')).toContainText('0:00');
  await expect(line(page, 'Then they fell again.')).toHaveAttribute('aria-current', 'true', { timeout: 10_000 });
  await expect(line(page, 'Nobody expected that.')).toHaveAttribute('aria-current', 'true', { timeout: 10_000 });
  await hold(page);
  await line(page, 'Then they fell again.').getByRole('button').click();
  await at(page, 4);
  await page.screenshot({ path: SHOT('transcript') });
});

/// given: a translated Chinese video
/// when: an English and a Chinese word are searched, and only the original is shown
/// then: each search marks its line and moves between matches, and the choice of language changes the lines
test('search finds the original and the translation', async ({ page, request }) => {
  await sift(request, { search0001: { level: 70, language: 'zh', subtitle_status: 'done', transcript: '[[0,4,"春天价格上涨了。"],[4,9,"然后又下降了。"],[9,14,"价格稳定。"]]', subtitles: '[[0,4,"Prices rose in the spring."],[4,9,"Then they fell again."],[9,14,"Prices are stable."]]' } });
  await page.goto('/sift/video?id=yt:search0001&panel=transcript');
  const search = panel(page).getByRole('searchbox', { name: 'Search transcript' });
  await search.fill('prices');
  await expect(panel(page).getByText('1 of 2')).toBeVisible();
  await button(panel(page), 'Next match').click();
  await expect(panel(page).getByText('2 of 2')).toBeVisible();
  await expect(panel(page).locator('mark')).toHaveCount(2);
  await search.fill('下降');
  await expect(panel(page).getByText('1 of 1')).toBeVisible();
  await search.fill('');
  await panel(page).getByRole('radio', { name: 'Original' }).click();
  await expect(line(page, '春天价格上涨了。')).toBeVisible();
  await expect(line(page, 'Prices rose in the spring.')).toHaveCount(0);
  await panel(page).getByRole('radio', { name: 'Both' }).click();
  await expect(line(page, '春天价格上涨了。')).toContainText('Prices rose in the spring.');
});

/// given: a video that was not scored, with captions, and one without
/// when: Transcript is opened
/// then: the captions are shown without scoring the video; without captions the tab says so and offers Score now
test('an unscored video shows its captions', async ({ page, request }) => {
  const api = await sift(request, { captions01: {}, nothing001: {} }, { videos: { nothing001: { captions: {} } } });
  await page.goto('/sift/video?id=yt:captions01&panel=transcript');
  await expect(line(page, 'Then they fell again.')).toBeVisible({ timeout: 20_000 });
  expect((await api.get('videos/yt:captions01')).score).toBeNull();
  await page.goto('/sift/video?id=yt:nothing001&panel=transcript');
  await expect(panel(page)).toContainText('No captions', { timeout: 20_000 });
  await expect(button(panel(page), 'Score now')).toBeVisible();
});

/// given: the transcript of a 3.5-hour video with 5,040 lines
/// when: the tab is opened and scrolled from start to end
/// then: the first line is drawn within 300 ms in the median of 5, and no pause of the page is longer than 50 ms
test('a 3.5-hour transcript opens and scrolls quickly', async ({ page, request }) => {
  test.setTimeout(120_000);
  const lines = Array.from({ length: 5040 }, (_, n) => [n * 2.5, n * 2.5 + 2.5, `Line ${n} says something about the prices of bread in the village.`]);
  await sift(request, { verylong01: { level: 70, duration: 12_600, transcript: JSON.stringify(lines) } }, { refuse: ['*'] });
  await page.goto('/sift/video?id=yt:verylong01');
  await expect(button(page, 'Transcript')).toBeVisible();
  const spent: number[] = [];
  for (let turn = 0; turn < 6; turn += 1) {
    spent.push(await page.evaluate(() => new Promise<number>((done) => {
      const [begun, open] = [performance.now(), [...document.querySelectorAll('button')].find((one) => one.textContent?.trim() === 'Transcript' || one.getAttribute('aria-label') === 'Transcript')!];
      open.click();
      const look = () => (document.querySelector('[aria-label="Transcript"] li') ? done(performance.now() - begun) : requestAnimationFrame(look));
      requestAnimationFrame(look);
    })));
    if (turn < 5) { await button(page, 'Transcript').click(); await expect(panel(page)).toHaveCount(0); }
  }
  spent.sort((a, b) => a - b);
  console.log(`opened in ${spent.map(Math.round).join(', ')} ms`);
  expect(spent[2]).toBeLessThan(300);
  const pauses = await page.evaluate(async () => {
    const long: number[] = [];
    new PerformanceObserver((all) => all.getEntries().forEach((one) => long.push(Math.round(one.duration)))).observe({ type: 'longtask' });
    let box: Element | null = document.querySelector('[aria-label="Transcript"] li');
    while (box && box.scrollHeight <= box.clientHeight + 10) box = box.parentElement;
    const step = box!.scrollHeight / 200;
    for (let n = 0; n <= 200; n += 1) { box!.scrollTop = n * step; await new Promise(requestAnimationFrame); }
    await new Promise((done) => setTimeout(done, 300));
    return long;
  });
  expect(pauses, 'pauses over 50 ms').toEqual([]);
  await expect(line(page, 'Line 5039 ')).toBeVisible();
});
