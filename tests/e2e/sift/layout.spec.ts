/** How the pages of Sift arrange their parts at every width: scripts/sift-e2e.sh layout */
import { analysis, button, cards, evidence, expect, fits, sift, SHOT, test, watch } from './helpers';

import type { Locator, Page } from '@playwright/test';

const WIDTHS = [['narrow', 360, 780], ['phone', 412, 915], ['small', 640, 900], ['tablet', 820, 1180], ['desktop', 1280, 800], ['wide', 1920, 1080]] as const;
const TITLE = 'A very long title about the prices of bread in all the villages of the region, part twelve';
const claims = [
  { claim: 'Bread in the villages costs three times as much as it did ten years ago', at: 2, kind: 'fact', support: 'strong', note: 'Shown' },
  { claim: 'Prices will fall again next year', at: 9, kind: 'prediction', support: 'partial', note: 'Only stated' },
  { claim: 'Nobody bakes at home', at: 14, kind: 'fact', support: 'none', note: 'Only stated' },
];
const checked = [
  { ...claims[0], check: { verdict: 'confirmed', finding: 'The table shows it', links: [evidence('The prices of bread in the villages of the region: a survey in twelve parts and one appendix')] } },
  { ...claims[1], check: { verdict: 'partly', finding: 'It depends', links: [] } },
  { ...claims[2], check: { verdict: 'disputed', finding: 'Many do', links: [] } },
];
const sources = [
  { name: 'Statistics office of the region, survey of prices in the villages', type: 'document_or_data', used_for: 'facts', interest: 'Owned by the government' },
  { name: 'Evening newspaper', type: 'news', used_for: 'both', interest: 'Owned by a publisher' },
];

const box = async (part: Locator) => (await part.boundingBox())!;
/** The parts lie in one line. */
async function inLine(parts: Locator, what: string): Promise<void> {
  const middles = await parts.evaluateAll((all) => all.map((part) => part.getBoundingClientRect()).filter(({ width }) => width > 0).map(({ top, height }) => Math.round(top + height / 2)));
  expect(middles.length, `${what} are there`).toBeGreaterThan(1);
  expect(Math.max(...middles) - Math.min(...middles), `${what} are in one line: ${middles}`).toBeLessThanOrEqual(2);
}
const left = async (part: Locator) => Math.round((await box(part)).x);

for (const [name, width, height] of WIDTHS) {
  /// given: a video with a long title, claims and sources
  /// when: its page and its tabs are opened
  /// then: no button is squeezed into the next line, and everything begins at the same edge
  test(`the video page at ${width}`, async ({ page, request }) => {
    test.setTimeout(60_000);
    await sift(request, { layout0001: { title: TITLE, channel: 'The Village Economics Institute', analysis: analysis(80, { claims, source_list: sources }) }, layout0002: { title: 'Checked claims', analysis: analysis(70, { claims: checked, source_list: sources }) } });
    await page.setViewportSize({ width, height });
    await watch(page, 'layout0001');
    const marks = page.getByRole('group', { name: 'Video actions' });
    const panels = page.getByRole('group', { name: 'Panels' });
    await inLine(marks.locator('button, a'), 'the marks');
    await inLine(panels.locator('button'), 'the panel buttons');
    if (width < 500) {
      const [one, two] = await Promise.all([box(marks), box(panels)]);
      expect([Math.round(one.x), Math.round(one.width)], 'both rows have the same edges').toEqual([Math.round(two.x), Math.round(two.width)]);
      const [chat, transcript] = await Promise.all([box(button(panels, 'Chat')), box(button(panels, 'Transcript'))]);
      expect(Math.abs(chat.width - transcript.width), 'two equal halves').toBeLessThanOrEqual(1);
    }
    const title = page.getByRole('heading', { name: TITLE });
    expect(await left(page.getByRole('list', { name: 'Video details' })), 'the details begin where the title does').toBe(await left(title));
    await fits(page, `video at ${width}`);
    await page.screenshot({ path: SHOT(`layout-video-${name}`) });

    for (const tab of ['claims', 'sources']) {
      await page.goto(`/sift/video?id=yt:layout0002&tab=${tab}`);
      const panel = page.getByRole('tabpanel');
      const all = button(panel, 'Expand all');
      await expect(all).toBeVisible();
      const [toolbar, list, first] = await Promise.all([box(all), box(panel.locator('ul').first()), box(panel.locator('ul').first().locator('li button').first())]);
      expect(Math.abs(toolbar.x + toolbar.width - (list.x + list.width)), `${tab}: Expand all is at the right edge`).toBeLessThanOrEqual(12);
      expect(toolbar.y - (await box(panel)).y, `${tab}: Expand all is in the first line`).toBeLessThan(24);
      expect(Math.abs(first.x - list.x), `${tab}: the rows begin at the edge`).toBeLessThanOrEqual(1);
      await all.click();
      await page.waitForTimeout(250);
      await fits(page, `${tab} at ${width}`);
      await page.screenshot({ path: SHOT(`layout-${tab}-${name}`) });
    }
    await page.goto('/sift/video?id=yt:layout0002&tab=score');
    await expect(page.getByRole('tabpanel').getByRole('table').first()).toBeVisible();
    await fits(page, `score at ${width}`);
    await page.screenshot({ path: SHOT(`layout-score-${name}`) });
  });

  /// given: a creator with videos, and a topic with subjects
  /// when: their pages and the settings of Sift are opened
  /// then: the header of the creator has as much room below as above, and nothing runs off the screen
  test(`creators, topics and settings at ${width}`, async ({ page, request }) => {
    test.setTimeout(60_000);
    await sift(request, { creator001: { level: 80, channel: 'Good Shop' }, creator002: { level: 60, channel: 'Good Shop' } });
    await page.setViewportSize({ width, height });
    await page.goto('/sift?view=creators');
    const card = page.getByRole('link', { name: /Good Shop/ }).first();
    await expect(card.getByRole('img', { name: /^Reputation \d+ of 100$/ })).toBeVisible();
    expect(await card.evaluate((one) => one.scrollHeight - one.clientHeight), 'nothing is cut off in the card of a creator').toBeLessThanOrEqual(0);
    await fits(page, `creators at ${width}`);
    await page.screenshot({ path: SHOT(`layout-creators-${name}`) });
    await card.click();
    const heading = page.getByRole('heading', { name: 'Good Shop' });
    await expect(heading).toBeVisible();
    const header = page.locator('header').filter({ has: heading });
    const [part, details, first] = [await box(header), await box(header.getByRole('list', { name: 'Creator details' })), await box(cards(page).first())];
    expect(part.y + part.height - (details.y + details.height), 'room below the header').toBeGreaterThanOrEqual(14);
    expect(first.y, 'the videos begin below the header').toBeGreaterThanOrEqual(part.y + part.height);
    await fits(page, `creator at ${width}`);
    await page.screenshot({ path: SHOT(`layout-creator-${name}`) });
    for (const address of ['/sift?view=topics', '/settings?section=sift', '/settings?section=sift&tab=accounts', '/settings?section=sift&tab=points']) {
      await page.goto(address);
      await page.waitForLoadState('networkidle').catch(() => undefined);
      await fits(page, `${address} at ${width}`);
      if (address === '/settings?section=sift') await controlsUnderLabels(page);
      await page.screenshot({ path: SHOT(`layout-${address.replace(/\W+/g, '-').slice(1)}-${name}`) });
    }
  });
}

/** A control that is below the name of its setting begins where the name does. */
async function controlsUnderLabels(page: Page): Promise<void> {
  const off = await page.locator('[data-setting]').evaluateAll((rows) => rows.flatMap((row) => {
    const label = row.querySelector('.text-sm.font-medium');
    // The first thing in the box after the one of the name: a button, a select or a list of badges.
    const control = label?.parentElement?.nextElementSibling?.firstElementChild;
    if (!label || !control) return [];
    const [name, use] = [label.getBoundingClientRect(), control.getBoundingClientRect()];
    return use.top >= name.bottom && Math.abs(use.left - name.left) > 1 ? [`${label.textContent}: ${name.left} and ${use.left}`] : [];
  }));
  expect(off).toEqual([]);
}
