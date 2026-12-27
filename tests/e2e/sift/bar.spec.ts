/** Sift's top bar: scripts/sift-e2e.sh bar */
import { button, card, cards, expect, sift, SHOT, test } from './helpers';

/// given: videos of two creators, and one of them open
/// when: a search is typed in For you, in Creators and on the video page
/// then: For you and the video page open All videos with the results, Creators lists the creators found, and Back returns to where the search began
test('the search is in every section', async ({ page, request }) => {
  await sift(request, { bread00001: { level: 80, title: 'New bread', channel: 'Bakery', creator: 'yt:bakery' }, tools00001: { level: 70, title: 'Old tools', channel: 'Workshop', creator: 'yt:workshop' } });
  await page.goto('/sift');
  await expect(cards(page)).toHaveCount(2);
  await page.keyboard.press('/');
  await expect(page.getByRole('searchbox', { name: 'Search videos' })).toBeFocused();
  await page.keyboard.type('bread');
  await expect(page).toHaveURL(/view=all&q=bread/);
  await expect(page.getByRole('tab', { name: 'All videos' })).toHaveAttribute('aria-selected', 'true');
  await expect(cards(page)).toHaveCount(1);
  await expect(page.getByRole('searchbox', { name: 'Search videos' })).toBeFocused();
  await page.goBack();
  await expect(page.getByRole('tab', { name: 'For you' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('searchbox', { name: 'Search videos' })).toHaveValue('');
  await page.getByRole('tab', { name: 'Creators' }).click();
  await page.getByRole('searchbox', { name: 'Search creators' }).fill('work');
  await expect(page.getByRole('link', { name: 'Workshop' })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Bakery' })).toHaveCount(0);
  await page.goto('/sift/video?id=yt:bread00001');
  const search = page.getByRole('searchbox', { name: 'Search videos' });
  await search.fill('tools');
  await search.press('Enter');
  await expect(page).toHaveURL(/\/sift\?view=all&q=tools/);
  await expect(card(page, 'Old tools')).toBeVisible();
  await expect(cards(page)).toHaveCount(1);
});

/// given: scored videos of one topic, and a second topic without videos
/// when: a topic is pressed over the list, and the page is reloaded
/// then: the list shows only its videos, the choice is kept, and All topics shows everything again
test('a topic narrows the list', async ({ page, request }) => {
  const api = await sift(request, { econ000001: { level: 80 }, econ000002: { level: 70 } }, { search: { '*': [] } });
  await api.post('topics', { name: 'Gardens', notes: '' });
  await page.goto('/sift');
  const topics = page.getByRole('group', { name: 'Topic' });
  await expect(topics.getByRole('radio', { name: 'All topics' })).toBeChecked();
  await topics.getByRole('radio', { name: 'Gardens' }).click();
  await expect(page.getByText('No results')).toBeVisible();
  await page.reload();
  await expect(topics.getByRole('radio', { name: 'Gardens' })).toBeChecked();
  await topics.getByRole('radio', { name: 'Economy' }).click();
  await expect(cards(page)).toHaveCount(2);
  await topics.getByRole('radio', { name: 'All topics' }).click();
  await expect(page).toHaveURL(/\/sift$/);
});

/// given: one scored, one failed and one video that is being scored
/// when: the status in the bar is pressed
/// then: it names the video, and its counts open the lists they count
test('the status shows what is being scored', async ({ page, request }) => {
  const api = await sift(request, { done000001: { level: 60 }, fail000001: { title: 'Failed bread', status: 'failed', error: 'No sound' }, live000001: { title: 'Scored live' } }, { aiSeconds: { reading: 8 } });
  await page.goto('/sift');
  await api.post('videos/yt:live000001/score');
  await button(page.getByRole('status'), 'Scoring 1 video').click();
  const details = page.getByRole('dialog').filter({ hasText: 'Queued' });
  await expect(details.getByRole('link', { name: 'Scored live' })).toBeVisible();
  await page.screenshot({ path: SHOT('status') });
  await details.getByRole('link', { name: /Failed/ }).click();
  await expect(details).toHaveCount(0);
  await expect(page).toHaveURL(/filter=failed/);
  await expect(card(page, 'Failed bread')).toBeVisible();
  await expect(cards(page)).toHaveCount(1);
});

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  /// given: videos on a phone
  /// when: a section is pressed at the lower edge, and a filter is chosen behind the Filters button
  /// then: the section opens, the sections stay at the lower edge without covering the last card, and the filter is used
  test('sections are at the lower edge', async ({ page, request }) => {
    await sift(request, { fine000001: { level: 80 }, fine000002: { level: 70 }, fail000001: { title: 'Failed bread', status: 'failed', error: 'No sound' } });
    await page.goto('/sift');
    const sections = page.getByRole('tablist', { name: 'Sections' });
    const box = (await sections.boundingBox())!;
    expect(Math.round(box.y + box.height), 'the sections end at the lower edge').toBe(844);
    await page.getByRole('tab', { name: 'All videos' }).tap();
    await expect(cards(page)).toHaveCount(3);
    await cards(page).last().scrollIntoViewIfNeeded();
    const last = (await cards(page).last().boundingBox())!;
    expect(last.y + last.height, 'the last card ends above the sections').toBeLessThanOrEqual(box.y + 1);
    await button(page, 'Filters').tap();
    await page.getByRole('combobox', { name: 'Status' }).tap();
    await page.getByRole('option', { name: 'Failed' }).tap();
    await expect(page).toHaveURL(/filter=failed/);
    await page.keyboard.press('Escape');
    await expect(button(page, 'Filters, some are set')).toBeVisible();
    await expect(cards(page)).toHaveCount(1);
    await page.screenshot({ path: SHOT('phone-sections') });
  });
});
