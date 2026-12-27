/** Sift's pages and settings: scripts/sift-e2e.sh pages */
import { alert, analysis, asked, button, card, cards, expect, fits, sift, SHOT, test, world, type Old } from './helpers';

const many = (count: number, more: (at: number) => Old): Record<string, Old> =>
  Object.fromEntries(Array.from({ length: count }, (_, at) => [`many${String(at).padStart(6, '0')}`, { title: `Number ${at}`, ...more(at) }]));

/// given: five scored videos, one of them foreign with an English title, and one half watched
/// when: For you is opened
/// then: the best is first and larger than the others, and each card shows its score, creator, length and age, the English title with the original below it, and how far it was watched; every score bar has the same length, whatever moved the score
test('For you shows a large first video and what each one is', async ({ page, request }) => {
  await sift(request, {
    best000001: { level: 90, title: 'The best one', channel: 'Good Shop' }, half000001: { level: 60, title: 'Half watched', position: 15, position_at: 1766700600 },
    fore000001: { level: 70, title: '价格上涨', title_en: 'Prices rise', language: 'zh', subtitle_status: 'done', subtitles: '[[0,4,"One."]]' },
    other00001: { level: 40, title: 'Loud music', analysis: analysis(40, { sound: { music: 100, effects: 100, clips: [] } }) }, other00002: { level: 30 },
  });
  await page.goto('/sift');
  await expect(cards(page)).toHaveCount(5);
  await expect(card(page, 'Loud music').getByRole('img', { name: /Background music/ })).toBeVisible();
  const bars = await page.getByRole('img', { name: /^Score \d+ of 100$/ }).evaluateAll((all) => all.map((bar) => Math.round(bar.getBoundingClientRect().width)));
  expect([bars.length, new Set(bars).size], 'five score bars of one length').toEqual([5, 1]);
  const first = cards(page).first();
  await expect(first).toContainText('The best one');
  await expect(first).toContainText('Good Shop');
  await expect(first).toContainText('0:30');
  await expect(first).toContainText(/5 days ago/);
  await expect(first.getByTestId('score')).toHaveText(/^\d+$/);
  const [large, small] = [await first.boundingBox(), await cards(page).nth(1).boundingBox()];
  expect((large?.width ?? 0) / (small?.width ?? 1), 'the first card is larger').toBeGreaterThan(1.3);
  await expect(card(page, 'Prices rise')).toContainText('价格上涨');
  await expect(card(page, 'Half watched').getByRole('progressbar', { name: 'Watched' })).toHaveAttribute('aria-valuenow', '50');
  await page.screenshot({ path: SHOT('for-you') });
});

/// given: two scored videos in For you
/// when: the user likes one and dislikes the other from their pages
/// then: the liked one stays marked after a reload, and the disliked one leaves For you
test('a like stays and a dislike removes the video', async ({ page, request }) => {
  await sift(request, { liked00001: { level: 70 }, unliked001: { level: 80 } });
  await page.goto('/sift');
  await card(page, 'Video liked00001').getByRole('link').first().click();
  await button(page, 'Like').click();
  await expect(button(page, 'Like')).toHaveAttribute('aria-pressed', 'true');
  await page.reload();
  await expect(button(page, 'Like')).toHaveAttribute('aria-pressed', 'true');
  await page.goto('/sift/video?id=yt:unliked001');
  await button(page, 'Dislike').click();
  await expect(button(page, 'Dislike')).toHaveAttribute('aria-pressed', 'true');
  await page.goto('/sift');
  await expect(card(page, 'Video liked00001')).toHaveCount(1);
  await expect(card(page, 'Video unliked001')).toHaveCount(0);
});

/// given: scored, queued and failed videos of different ages
/// when: All videos is searched, sorted by date and filtered to Queued, and the page is reloaded
/// then: the list and the address keep each choice
test('search, order and filter are kept after a reload', async ({ page, request }) => {
  await sift(request, { scored0001: { level: 60, title: 'Old bread', published: '2024-01-02' }, scored0002: { level: 80, title: 'New bread' }, queued0001: { title: 'Queued bread' }, failed0001: { title: 'Failed bread', status: 'failed', error: 'No sound' } });
  await page.goto('/sift?view=all');
  await expect(cards(page)).toHaveCount(4);
  await page.getByRole('searchbox', { name: 'Search videos' }).fill('new');
  await expect(cards(page)).toHaveCount(1);
  await page.getByRole('searchbox', { name: 'Search videos' }).fill('');
  await page.getByRole('combobox', { name: 'Sort' }).click();
  await page.getByRole('option', { name: 'Date' }).click();
  await page.getByRole('combobox', { name: 'Status' }).click();
  await page.getByRole('option', { name: 'Scored', exact: true }).click();
  await expect(cards(page)).toHaveCount(2);
  await page.reload();
  await expect(cards(page)).toHaveCount(2);
  await expect(cards(page).first()).toContainText('New bread');
  await expect(page.getByRole('combobox', { name: 'Status' })).toContainText('Scored');
  await page.getByRole('combobox', { name: 'Status' }).click();
  await page.getByRole('option', { name: 'Failed' }).click();
  await expect(card(page, 'Failed bread')).toContainText('No sound');
});

/// given: 200 scored videos
/// when: the user scrolls to the end, opens a video and goes back
/// then: every video was reachable, far fewer than 200 cards exist at once, and the list is where it was
test('a long list loads while scrolling and keeps its place', async ({ page, request }) => {
  await sift(request, many(200, (at) => ({ level: at % 100 })));
  await page.goto('/sift?view=all');
  await expect(cards(page).first()).toBeVisible();
  const seen = new Set<string>();
  for (let turn = 0; turn < 120 && seen.size < 200; turn += 1) {
    for (const id of await cards(page).evaluateAll((all) => all.map((one) => one.getAttribute('data-video-id') ?? ''))) seen.add(id);
    expect(await cards(page).count(), 'cards at once').toBeLessThan(100);
    await page.mouse.move(700, 600);
    await page.mouse.wheel(0, 700);
    await page.waitForTimeout(80);
  }
  expect(seen.size).toBe(200);
  await page.mouse.wheel(0, -1500);
  await page.waitForTimeout(400);
  const target = cards(page).nth(Math.floor((await cards(page).count()) / 2));
  await target.scrollIntoViewIfNeeded();
  const [id, before] = [await target.getAttribute('data-video-id'), await target.boundingBox()];
  await target.getByRole('link').first().click();
  await expect(page).toHaveURL(/\/sift\/video/);
  await page.goBack();
  const again = page.locator(`[data-video-id="${id}"]`);
  await expect(again).toBeInViewport();
  expect(Math.abs(((await again.boundingBox())?.y ?? 0) - (before?.y ?? 0)), 'moved by').toBeLessThan(40);
});

/// given: a saved, a started and a watched video
/// when: Library is opened
/// then: each is in its own list
test('the library has saved, started and watched videos', async ({ page, request }) => {
  await sift(request, { saved00001: { level: 50, saved: 1 }, started001: { level: 50, position: 12, position_at: 1766700600 }, watched001: { level: 50, watched: 1766700600 } });
  await page.goto('/sift?view=library');
  for (const [name, title] of [['Saved', 'Video saved00001'], ['Continue watching', 'Video started001'], ['Watched', 'Video watched001']]) {
    const list = page.getByRole('region', { name, exact: true });
    await expect(list.getByTestId('video-card')).toHaveCount(1);
    await expect(list).toContainText(title);
  }
});

/// given: videos of two creators
/// when: Creators is searched and one is opened
/// then: the creator's reputation and only their videos are shown
test('a creator has a page', async ({ page, request }) => {
  await sift(request, { shop000001: { level: 80, channel: 'Good Shop', channel_id: 'UCshop', creator: 'yt:UCshop' }, shop000002: { level: 70, channel: 'Good Shop', channel_id: 'UCshop', creator: 'yt:UCshop' }, other00001: { level: 40, channel: 'Other' } });
  await page.goto('/sift?view=creators');
  await page.getByRole('searchbox', { name: 'Search creators' }).fill('good');
  await expect(page.getByRole('link', { name: /Other/ })).toHaveCount(0);
  await page.getByRole('link', { name: /Good Shop/ }).click();
  await expect(page.getByRole('heading', { name: 'Good Shop' })).toBeVisible();
  await expect(page.getByText(/Reputation\D*\d+/)).toBeVisible();
  await expect(cards(page)).toHaveCount(2);
});

/// given: Sift without topics
/// when: a topic is added, opened, paused and deleted
/// then: the empty page offers Add topic, the 16 subjects with their phrases appear without a reload, Pause is kept, and Delete asks first
test('a topic is added, paused and deleted', async ({ page, request }) => {
  await sift(request, {}, { search: { '*': [] } });
  await page.goto('/sift');
  await button(page, 'Add topic').click();
  const dialog = page.getByRole('dialog', { name: 'Add topic' });
  await dialog.getByRole('textbox', { name: 'Name' }).fill('Bread prices');
  await dialog.getByRole('textbox', { name: 'Notes' }).fill('In villages');
  await button(dialog, 'Add').click();
  await page.getByRole('tab', { name: 'Topics' }).click();
  const topic = page.getByRole('article', { name: 'Bread prices' });
  await expect(topic).toContainText('16 subjects', { timeout: 20_000 });
  await button(topic, 'Show subjects').click();
  await expect(topic).toContainText('Subject 3');
  await topic.getByRole('switch', { name: 'Search this topic' }).click();
  await page.reload();
  await expect(topic.getByRole('switch', { name: 'Search this topic' })).not.toBeChecked();
  await button(topic, 'Delete').click();
  await button(page.getByRole('alertdialog'), 'Delete').click();
  await expect(topic).toHaveCount(0);
});

/// given: an open page and a queued video whose scoring takes 3 seconds
/// when: Score now is requested elsewhere
/// then: the status changes to Scoring and the score appears, without a reload
test('the status changes without a reload', async ({ page, request }) => {
  const api = await sift(request, { live000001: { title: 'Scored live' } }, { aiSeconds: { reading: 3 } });
  await page.goto('/sift?view=all');
  await page.evaluate(() => { (window as unknown as { mark: number }).mark = 1; });
  await expect(card(page, 'Scored live').getByTestId('score')).toHaveCount(0);
  await api.post('videos/yt:live000001/score');
  await expect(page.getByRole('status').filter({ hasText: 'Scoring' })).toBeVisible();
  await expect(card(page, 'Scored live').getByTestId('score')).toHaveText(/^\d+$/, { timeout: 30_000 });
  expect(await page.evaluate(() => (window as unknown as { mark?: number }).mark)).toBe(1);
});

/// given: a list that cannot be loaded, and YouTube refusing every request
/// when: the pages are opened
/// then: the page gives the reason and Try again works; the refusal is named with the time of the next attempt
test('a failure has a reason and a next step', async ({ page, request }) => {
  const api = await sift(request, { fine000001: { level: 70 } });
  await page.route(/\/api\/sift\/videos\?/, (route) => route.fulfill({ status: 500, json: { error: 'The database is locked' } }));
  await page.goto('/sift?view=all');
  await expect(alert(page)).toContainText('The database is locked');
  await page.unroute(/\/api\/sift\/videos\?/);
  await button(page, 'Try again').click();
  await expect(cards(page)).toHaveCount(1);
  await world({ refuse: ['*'] });
  await api.put('settings', { paused: false, searchMinutes: 60 });
  await api.post('search');
  await expect(page.getByText(/YouTube is refusing requests.*(next attempt|trying again) (at|in)/i)).toBeVisible({ timeout: 30_000 });
});

/// given: a scored video with claims, sources, a viewpoint, loud music and signs of an AI-written script
/// when: its page is opened
/// then: the page shows the verdict, summary, each criterion with its points and reason, the claims with verdict and link, the speaker, the viewpoint as not scored, the sources, the places with music, the quotes, the model and date, and six videos under Up next
test('the video page explains the score', async ({ page, request }) => {
  await sift(request, {
    explained1: { analysis: analysis(75, { stance: 'left', stance_note: 'Favours rent limits', ai_use: 'script', ai_confidence: 60, ai_evidence: [{ quote: 'In the ever-changing landscape', why: 'A stock phrase' }], sound: { music: 80, effects: 10, clips: [{ at: 9, music: 80, effects: 10 }] } }) },
    ...many(8, (at) => ({ level: 50 + at })),
  });
  await page.goto('/sift/video?id=yt:explained1');
  const score = page.getByRole('region', { name: 'Score', exact: true });
  await expect(page.getByText('Worth it for the data.')).toBeVisible();
  await expect(page.getByText('Prices rose and fell.')).toBeVisible();
  await expect(score.getByRole('row', { name: /Reasoning/ })).toContainText(/[+−]\d+/);
  await expect(score.getByRole('row', { name: /Reasoning/ })).toContainText('Shows each step');
  const scored = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric' }).format(Date.now() - 3_600_000);
  await expect(score).toContainText(new RegExp(`Scored (by .+ )?on ${scored}`));
  const claims = page.getByRole('region', { name: 'Claims' });
  await expect(claims).toContainText('Confirmed');
  await expect(claims.getByRole('link', { name: 'Report' })).toHaveAttribute('href', 'https://example.com/found');
  await expect(page.getByText('An economist, paid by a university')).toBeVisible();
  await expect(page.getByText(/Favours rent limits/)).toBeVisible();
  await expect(page.getByText(/not part of the score/i)).toBeVisible();
  await expect(page.getByRole('region', { name: 'Sources' })).toContainText('Statistics office');
  await expect(page.getByRole('region', { name: 'Sound' }).getByRole('button', { name: '0:09' })).toBeVisible();
  await expect(page.getByText('In the ever-changing landscape')).toBeVisible();
  await expect(page.getByRole('region', { name: 'Up next' }).getByTestId('video-card')).toHaveCount(6);
  await expect(page.getByRole('link', { name: 'Open on YouTube' })).toHaveAttribute('href', 'https://www.youtube.com/watch?v=explained1');
  await page.screenshot({ path: SHOT('video-page'), fullPage: true });
});

/// given: Settings > Sift with a scored video
/// when: the points of Reasoning are changed and reset, and an own criterion is added from a suggestion
/// then: the score of the video changes at once and returns, and the criterion is listed and can be deleted
test('points and own criteria are changed in Settings', async ({ page, request }) => {
  const api = await sift(request, { points0001: { level: 60 } });
  const score = async () => (await api.get('videos/yt:points0001')).score as number;
  const before = await score();
  await page.goto('/settings?section=sift');
  const row = page.getByRole('group', { name: 'Reasoning' });
  await row.getByRole('spinbutton', { name: 'Highest' }).fill('5');
  await row.getByRole('spinbutton', { name: 'Highest' }).press('Enter');
  await expect.poll(score).toBeLessThan(before);
  await button(page, 'Reset points').click();
  await expect.poll(score).toBe(before);
  await button(page, 'Add criterion').click();
  const dialog = page.getByRole('dialog', { name: 'Add criterion' });
  await dialog.getByRole('group', { name: 'Suggestions' }).getByRole('button').first().click();
  const text = await dialog.getByRole('textbox', { name: 'Criterion' }).inputValue();
  expect(text.length).toBeGreaterThan(5);
  await button(dialog, 'Add').click();
  const own = page.getByRole('listitem').filter({ hasText: text });
  await expect(own).toBeVisible();
  await button(own, 'Delete').click();
  await expect(own).toHaveCount(0);
});

/// given: Settings > Sift
/// when: the search interval, daily limit, pause, languages, skip segments, notifications and the weekly share are changed and the page is reloaded
/// then: every choice is kept, the estimated weekly usage is shown, and the credits are listed
test('the other settings are kept', async ({ page, request }) => {
  await sift(request);
  await page.goto('/settings?section=sift');
  const fill = async (name: string, value: string) => { const field = page.getByRole('spinbutton', { name }); await field.fill(value); await field.press('Enter'); };
  await fill('Daily limit', '40');
  await fill('Weekly usage limit', '3');
  await fill('Notify from score', '90');
  for (const [name, option] of [['Search interval', '3 hours'], ['Sponsor', 'Show'], ['Translation model', 'Sonnet']]) {
    await page.getByRole('combobox', { name }).click();
    await page.getByRole('option', { name: option, exact: true }).click();
  }
  await button(page, 'Add language').click();
  await page.getByRole('option', { name: 'Urdu' }).click();
  await page.keyboard.press('Escape');
  await page.reload();
  await expect(page.getByRole('spinbutton', { name: 'Daily limit' })).toHaveValue('40');
  await expect(page.getByRole('spinbutton', { name: 'Weekly usage limit' })).toHaveValue('3');
  await expect(page.getByRole('spinbutton', { name: 'Notify from score' })).toHaveValue('90');
  await expect(page.getByRole('combobox', { name: 'Search interval' })).toContainText('3 hours');
  await expect(page.getByRole('combobox', { name: 'Sponsor' })).toContainText('Show');
  await expect(page.getByRole('combobox', { name: 'Translation model' })).toContainText('Sonnet');
  await expect(page.getByText('Urdu')).toBeVisible();
  await expect(page.getByText(/about \d+(\.\d+)?% of the weekly limit/)).toBeVisible();
  await expect(page.getByRole('link', { name: 'SponsorBlock' })).toBeVisible();
});

/// given: a stopped background because the weekly share is used up, and a video that disagrees with the common view
/// when: For you is opened
/// then: the page says that scoring is paused and until when, and the video has a "Different view" badge with its reason on the video page
test('a pause and a different view are explained', async ({ page, request }) => {
  const api = await sift(request, many(6, (at) => ({ level: 60 + at })), { ai: { score: { common_view: 'disagrees', common_view_note: 'Most coverage expects a rise', title_en: 'Against the view' } }, videos: { differs001: {} } });
  await api.put('settings', { usage: { limitPercent: 0 } });
  await world({ search: { '*': ['differs001'] } });
  await api.post('topics', { name: 'Prices', notes: '' });
  await api.put('settings', { usage: { limitPercent: 50 }, paused: false });
  await expect.poll(async () => (await api.get('videos?view=all&filter=scored')).total, { timeout: 40_000 }).toBe(7);
  await api.put('settings', { usage: { limitPercent: 0 } });
  await page.goto('/sift');
  await expect(page.getByText(/Scoring is paused/)).toBeVisible({ timeout: 20_000 });
  const badge = cards(page).filter({ hasText: 'Different view' });
  await expect(badge).toHaveCount(1);
  await badge.getByRole('link').first().click();
  await expect(page.getByText('Most coverage expects a rise')).toBeVisible();
  expect((await asked({ kind: 'ai', step: 'score' })).length).toBe(1);
});

/// given: an enabled Sift without videos or topics, answers that take a second, and then answers that fail
/// when: each page is opened
/// then: it shows that it is loading, says what is missing with a next step, and for a failure the reason with Try again, which works; Atelier's bar stays usable
test('empty, loading and failed pages say what is happening', async ({ page, request }) => {
  const api = await sift(request);
  for (const { id } of await api.get('topics')) await api.ask('DELETE', `topics/${id}`);
  let answer: 'slow' | 'fail' | 'usual' = 'slow';
  await page.route(/\/api\/sift\/(videos|creators|topics)(\?|$)/, async (route) => {
    if (answer === 'fail') return route.fulfill({ status: 500, json: { error: 'The database is locked' } });
    if (answer === 'slow') await new Promise((done) => setTimeout(done, 1000));
    return route.continue();
  });
  const main = page.getByRole('main');
  for (const [view, next] of [['forYou', 'Add topic'], ['all', 'Add topic'], ['library', 'For you'], ['creators', 'Add topic'], ['topics', 'Add topic']] as const) {
    answer = 'slow';
    await page.goto(`/sift?view=${view}`);
    await expect(main.getByRole('status', { name: /Loading/ }).first(), `${view} is loading`).toBeVisible();
    await expect(main.getByText(/^No /).first(), `${view} is empty`).toBeVisible();
    await expect(main.getByRole('button', { name: next }).or(main.getByRole('link', { name: next })).first()).toBeVisible();
    await fits(page, `${view} without videos`);
    answer = 'fail';
    await page.reload();
    await expect(alert(page)).toContainText('The database is locked');
    await expect(page.getByRole('link', { name: 'Sift' }).first()).toBeVisible();
    answer = 'usual';
    await button(page, 'Try again').click();
    await expect(alert(page)).toHaveCount(0);
  }
});
