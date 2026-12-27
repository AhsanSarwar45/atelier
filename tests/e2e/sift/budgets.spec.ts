/** The page budgets with 300,000 videos: scripts/sift-e2e.sh budgets */
import { Api, cards, expect, manyOldVideos, sift, test } from './helpers';

const median = (all: number[]) => [...all].sort((a, b) => a - b)[Math.floor(all.length / 2)];

/// given: 300,000 videos, of which 3,000 are scored
/// when: For you is loaded 5 times, and the user changes between the pages
/// then: the first card is drawn within 300 ms, and a page change within 50 ms, in the median
test('pages are quick with 300,000 videos', async ({ page, request }) => {
  test.setTimeout(170_000);
  await sift(request);
  manyOldVideos(300_000);
  await new Api(request).post('import');
  await page.addInitScript(() => {
    const look = () => (document.querySelector('[data-testid="video-card"]') ? requestAnimationFrame(() => Object.assign(window, { drawn: performance.now() })) : requestAnimationFrame(look));
    look();
  });
  const drawn: number[] = [];
  for (let turn = 0; turn < 6; turn += 1) {
    await page.goto('/sift');
    drawn.push(await page.waitForFunction(() => (window as unknown as { drawn?: number }).drawn).then((one) => one.jsonValue() as Promise<number>));
  }
  console.log(`first card after ${drawn.map(Math.round).join(', ')} ms`);
  expect(median(drawn.slice(1)), 'first paint').toBeLessThan(300);
  await expect(cards(page).first()).toBeVisible();
  const spent: number[] = [];
  for (const name of ['All videos', 'Creators', 'For you', 'All videos', 'Creators', 'For you', 'All videos', 'For you']) {
    spent.push(await page.evaluate((label) => new Promise<number>((done) => {
      const tab = [...document.querySelectorAll<HTMLElement>('[role=tab]')].find((one) => one.textContent?.trim() === label)!;
      const begun = performance.now();
      for (const type of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']) tab.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0 }));
      const look = () => {
        const shown = document.querySelector(`[role=tabpanel][aria-labelledby="${tab.id}"]`);
        if (shown && shown.querySelector('a')) requestAnimationFrame(() => done(performance.now() - begun)); else requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    }), name));
  }
  console.log(`page changes in ${spent.map(Math.round).join(', ')} ms`);
  expect(median(spent.slice(2)), 'page change').toBeLessThan(50);
});
