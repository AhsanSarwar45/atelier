/** The chat beside a video: scripts/sift-e2e.sh chat */
import { asked, at, button, expect, hold, player, playing, sift, SHOT, test, time, watch } from './helpers';

const panel = (page: Parameters<typeof player>[0]) => page.getByRole('complementary', { name: 'Chat' });
const input = (page: Parameters<typeof player>[0]) => panel(page).getByRole('textbox', { name: /message/i });

/// given: a playing video with its panel closed
/// when: Chat is opened, a message is sent, and the panel is closed
/// then: opening starts no agent, the reply appears beside the video, and the video plays all the time in the same element
test('the video continues while the user chats', async ({ page, request }) => {
  test.setTimeout(90_000);
  await sift(request, { chatting01: { level: 70, duration: 120 } });
  await watch(page, 'chatting01');
  await page.evaluate(() => {
    const video = document.querySelector('video')!;
    const stops: string[] = [];
    for (const name of ['pause', 'emptied', 'waiting']) video.addEventListener(name, () => stops.push(name));
    Object.assign(window, { stops, theVideo: video });
  });
  await expect(panel(page)).toHaveCount(0);
  await button(page, 'Chat').click();
  await expect(input(page)).toBeVisible();
  await page.waitForTimeout(1000);
  expect(await asked({ kind: 'agent' }), 'opening the panel started an agent').toEqual([]);
  await input(page).fill('What does he mean?');
  await input(page).press('Enter');
  await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
  const [video, side] = [await player(page).boundingBox(), await panel(page).boundingBox()];
  expect(side!.x, 'the chat is beside the video').toBeGreaterThanOrEqual(video!.x + video!.width - 1);
  await page.screenshot({ path: SHOT('video-chat') });
  await button(page, 'Chat').click();
  await expect(panel(page)).toHaveCount(0);
  await playing(page);
  expect(await page.evaluate(() => { const own = window as unknown as { stops: string[]; theVideo: HTMLVideoElement }; return [own.stops, own.theVideo === document.querySelector('video')]; })).toEqual([[], true]);
});

/// given: a held video and the open chat
/// when: the user types text with every shortcut of the player in the message input
/// then: the text is in the input, and the position, speed, sound and size of the player are unchanged
test('typing in the chat never controls the player', async ({ page, request }) => {
  await sift(request, { typing0001: { level: 70 } });
  await watch(page, 'typing0001');
  await hold(page);
  await button(page, 'Chat').click();
  const state = () => page.evaluate(() => { const one = document.querySelector('video')!; return [one.currentTime, one.playbackRate, one.muted, one.volume, one.paused, document.fullscreenElement === null]; });
  const before = await state();
  await input(page).click();
  const text = 'k jlm cvqtfi 0123456789 ,. <> sN?';
  await page.keyboard.type(text);
  for (const key of ['ArrowLeft', 'ArrowUp', 'Home', 'End', 'Backspace']) await page.keyboard.press(key);
  expect(await state()).toEqual(before);
  await expect(input(page)).toHaveText(text.slice(0, -1));
});

/// given: a reply that names 0:20
/// when: the user selects that time
/// then: the video moves to 20 seconds
test('a time in a reply moves the video', async ({ page, request }) => {
  await sift(request, { timelink01: { level: 70 } });
  await watch(page, 'timelink01');
  await hold(page);
  await button(page, 'Chat').click();
  await input(page).fill('Where?');
  await input(page).press('Enter');
  await panel(page).getByRole('button', { name: '0:20' }).click({ timeout: 30_000 });
  await at(page, 20);
  expect(await time(page)).toBeGreaterThan(18);
});

/// given: a video with one chat
/// when: New chat is used, and the page is opened again
/// then: both chats are listed, each with its own messages, and a chat opened from the Sift project links back to its video
test('a video has several chats', async ({ page, request }) => {
  test.setTimeout(120_000);
  const api = await sift(request, { several001: { level: 70 } });
  await watch(page, 'several001', '&panel=chat');
  for (const text of ['The first question', 'The second question']) {
    await input(page).fill(text);
    await input(page).press('Enter');
    await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
    await button(panel(page), 'New chat').click();
    await expect(panel(page).getByText(text)).toHaveCount(0);
  }
  await watch(page, 'several001', '&panel=chat');
  await panel(page).getByRole('combobox', { name: 'Chat' }).click();
  await expect(page.getByRole('option')).toHaveCount(2);
  await page.getByRole('option').last().click();
  await expect(panel(page).getByText(/The (first|second) question/).first()).toBeVisible();
  const [chat] = await api.get('videos/yt:several001/chats');
  await page.goto(`/project?id=${chat.projectId}&tab=chat&chat=${chat.id}`);
  await page.getByRole('link', { name: /Video several001/ }).click();
  await expect(page).toHaveURL(/\/sift\/video\?id=yt(:|%3A)several001/);
});
